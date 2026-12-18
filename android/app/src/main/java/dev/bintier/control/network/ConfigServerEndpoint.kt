package dev.bintier.control.network

sealed interface ConfigEndpointResult {
    data class Valid(val url: String) : ConfigEndpointResult
    data object Invalid : ConfigEndpointResult
}

object ConfigServerEndpoint {
    private val allowedSchemes = setOf("udp", "tcp", "ws", "wss")
    private val hostnamePattern = Regex("^[A-Za-z0-9._-]+$")
    private val ipv6Pattern = Regex("^[0-9A-Fa-f:.]+$")

    fun build(base: String, username: String): ConfigEndpointResult {
        val normalized = normalize(base) ?: return ConfigEndpointResult.Invalid
        val account = username.trim()
        if (account.isEmpty()) return ConfigEndpointResult.Invalid
        return ConfigEndpointResult.Valid("$normalized/${percentEncode(account)}")
    }

    internal fun normalize(raw: String): String? {
        val value = raw.trim()
        if (value.isEmpty() || value.any { it.isWhitespace() || it.isISOControl() }) return null
        val separator = value.indexOf("://")
        if (separator <= 0) return null
        val scheme = value.substring(0, separator).lowercase()
        if (scheme !in allowedSchemes) return null
        val rest = value.substring(separator + 3)
        if (rest.isEmpty() || rest.any { it == '?' || it == '#' || it == '@' || it == '\\' }) return null

        val slash = rest.indexOf('/')
        val authority = if (slash >= 0) {
            if (slash != rest.lastIndex) return null
            rest.substring(0, slash)
        } else {
            rest
        }
        if (!validAuthority(authority)) return null
        return "$scheme://$authority"
    }

    private fun validAuthority(authority: String): Boolean {
        if (authority.isEmpty()) return false
        if (authority.startsWith('[')) {
            val close = authority.indexOf(']')
            if (close <= 1 || close >= authority.lastIndex) return false
            val host = authority.substring(1, close)
            if (!ipv6Pattern.matches(host) || !host.contains(':')) return false
            val suffix = authority.substring(close + 1)
            if (!suffix.startsWith(':')) return false
            return validPort(suffix.substring(1))
        }
        if (authority.contains('[') || authority.contains(']')) return false
        val colon = authority.lastIndexOf(':')
        if (colon <= 0 || colon != authority.indexOf(':')) return false
        val host = authority.substring(0, colon)
        if (!hostnamePattern.matches(host)) return false
        return validPort(authority.substring(colon + 1))
    }

    private fun validPort(raw: String): Boolean {
        if (raw.isEmpty() || raw.length > 5 || !raw.all { it in '0'..'9' }) return false
        val port = raw.toIntOrNull() ?: return false
        return port in 1..65535
    }

    internal fun percentEncode(value: String): String {
        val bytes = value.toByteArray(Charsets.UTF_8)
        val output = StringBuilder(bytes.size)
        for (byte in bytes) {
            val valueByte = byte.toInt() and 0xFF
            if (valueByte in 0x41..0x5A ||
                valueByte in 0x61..0x7A ||
                valueByte in 0x30..0x39 ||
                valueByte == 0x2D ||
                valueByte == 0x2E ||
                valueByte == 0x5F ||
                valueByte == 0x7E
            ) {
                output.append(valueByte.toChar())
            } else {
                output.append('%')
                output.append(HEX[valueByte ushr 4])
                output.append(HEX[valueByte and 0x0F])
            }
        }
        return output.toString()
    }

    private const val HEX = "0123456789ABCDEF"
}
