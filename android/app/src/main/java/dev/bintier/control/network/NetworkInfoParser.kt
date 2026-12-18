package dev.bintier.control.network

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.longOrNull

data class RunningNetworkInfo(
    val running: Boolean,
    val ipv4Address: Long?,
    val ipv4Prefix: Int?,
) {
    val ready: Boolean
        get() = running && ipv4Address != null && ipv4Prefix != null

    override fun toString(): String =
        "RunningNetworkInfo(running=$running, hasIpv4=${ipv4Address != null}, prefix=$ipv4Prefix)"
}

object NetworkInfoParser {
    private val json = Json { ignoreUnknownKeys = true }

    fun parse(raw: String?): Map<String, RunningNetworkInfo>? {
        if (raw.isNullOrBlank() || raw.length > MAX_JSON_CHARS) return null
        val root = runCatching { json.parseToJsonElement(raw) }.getOrNull() as? JsonObject ?: return null
        val map = root["map"] as? JsonObject ?: return null
        if (map.size > MAX_INSTANCES) return null
        val result = LinkedHashMap<String, RunningNetworkInfo>(map.size)
        for ((name, element) in map) {
            if (name.length !in 1..MAX_NAME_CHARS) return null
            val info = element as? JsonObject ?: return null
            val running = (info["running"] as? JsonPrimitive)?.booleanOrNull ?: false
            val myNode = info["my_node_info"] as? JsonObject
                ?: info["myNodeInfo"] as? JsonObject
            val virtualIpv4 = myNode?.get("virtual_ipv4") as? JsonObject
                ?: myNode?.get("virtualIpv4") as? JsonObject
            val address = virtualIpv4?.get("address") as? JsonObject
            val rawAddress = address?.get("addr")
            val ipv4 = parseUnsigned32(rawAddress)
            val rawPrefix = virtualIpv4?.get("network_length")
                ?: virtualIpv4?.get("networkLength")
            val prefix = parsePrefix(rawPrefix)
            result[name] = RunningNetworkInfo(
                running = running,
                ipv4Address = ipv4,
                ipv4Prefix = prefix,
            )
        }
        return result
    }

    private fun parseUnsigned32(element: JsonElement?): Long? {
        val primitive = element as? JsonPrimitive ?: return null
        if (primitive.isString) return null
        val value = primitive.longOrNull ?: return null
        return value.takeIf { it in 0..0xFFFF_FFFFL }
    }

    private fun parsePrefix(element: JsonElement?): Int? {
        val primitive = element as? JsonPrimitive ?: return null
        if (primitive.isString) return null
        val value = primitive.intOrNull ?: return null
        return value.takeIf { it in 0..32 }
    }

    private const val MAX_JSON_CHARS = 4_000_000
    private const val MAX_INSTANCES = 128
    private const val MAX_NAME_CHARS = 256
}
