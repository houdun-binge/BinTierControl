package dev.bintier.control.data

object Redactor {
    private val schemeUrl = Regex("""(?i)\b(?:https?|udp|tcp|wss?|bin|bineasytier)://[^\s<>"']+""")
    private val ipv4 = Regex("""(?i)\b(?:\d{1,3}\.){3}\d{1,3}(?::\d{1,5})?\b""")
    private val uuid = Regex("""(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b""")
    private val longHex = Regex("""(?i)\b[0-9a-f]{32,}\b""")
    private val sensitiveKey = Regex(
        """(?i)\b(?:machine_id|network_secret|peer_urls?|config_server|access_token|session_token|cookie|authorization)\b""",
    )

    fun containsSensitive(value: String): Boolean =
        schemeUrl.containsMatchIn(value) ||
            ipv4.containsMatchIn(value) ||
            uuid.containsMatchIn(value) ||
            longHex.containsMatchIn(value) ||
            sensitiveKey.containsMatchIn(value)

    fun sanitizeMessage(raw: String?, fallback: String): String {
        val cleaned = raw
            ?.replace(Regex("""[\u0000-\u001F\u007F]"""), " ")
            ?.replace(Regex("""\s+"""), " ")
            ?.trim()
            .orEmpty()
        if (cleaned.isEmpty() || cleaned.length > 200) return fallback
        if (containsSensitive(cleaned)) return fallback
        return cleaned
    }
}

