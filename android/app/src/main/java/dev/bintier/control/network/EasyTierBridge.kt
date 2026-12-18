package dev.bintier.control.network

import com.easytier.jni.EasyTierJNI
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

interface EasyTierBridge {
    fun startConfigServerClient(
        configServerUrl: String,
        hostname: String,
        machineId: String,
    ): Boolean

    fun stopConfigServerClient(): Boolean

    fun isConfigServerClientConnected(): Boolean

    fun collectNetworkInfos(): String?

    fun getSharedTunConfig(instanceNames: List<String>): TunBinding?

    fun attachSharedTunFd(instanceNames: List<String>, fd: Int): TunBinding?

    fun detachSharedTunFd(): Boolean
}

class JniEasyTierBridge : EasyTierBridge {
    override fun startConfigServerClient(
        configServerUrl: String,
        hostname: String,
        machineId: String,
    ): Boolean = guarded(false) {
        ensureLoaded()
        EasyTierJNI.startConfigServerClient(
            url = configServerUrl,
            hostname = hostname,
            machineId = machineId,
            secureMode = false,
            callback = null,
        ) == 0
    }

    override fun stopConfigServerClient(): Boolean = guarded(false) {
        ensureLoaded()
        EasyTierJNI.stopConfigServerClient() == 0
    }

    override fun isConfigServerClientConnected(): Boolean = guarded(false) {
        ensureLoaded()
        EasyTierJNI.isConfigServerClientConnected()
    }

    override fun collectNetworkInfos(): String? = guarded(null) {
        ensureLoaded()
        EasyTierJNI.collectNetworkInfos(64)
    }

    override fun getSharedTunConfig(instanceNames: List<String>): TunBinding? = guarded(null) {
        if (instanceNames.isEmpty()) return@guarded null
        ensureLoaded()
        TunBindingJson.parse(EasyTierJNI.getSharedTunConfig(instanceNames.toTypedArray()))
    }

    override fun attachSharedTunFd(instanceNames: List<String>, fd: Int): TunBinding? = guarded(null) {
        if (instanceNames.isEmpty() || fd <= 0) return@guarded null
        ensureLoaded()
        TunBindingJson.parse(EasyTierJNI.attachSharedTunFd(instanceNames.toTypedArray(), fd))
    }

    override fun detachSharedTunFd(): Boolean = guarded(false) {
        ensureLoaded()
        EasyTierJNI.detachSharedTunFd() == 0
    }

    private inline fun <T> guarded(fallback: T, block: () -> T): T =
        try {
            block()
        } catch (_: Throwable) {
            fallback
        }

    private fun ensureLoaded() {
        if (loaded) return
        synchronized(this) {
            if (!loaded) {
                System.loadLibrary("easytier_android_jni")
                loaded = true
            }
        }
    }

    private companion object {
        @Volatile
        var loaded = false
    }
}

object TunBindingJson {
    private val json = Json { ignoreUnknownKeys = true }

    fun parse(raw: String?): TunBinding? {
        if (raw.isNullOrBlank() || raw.length > 262_144) return null
        val root = runCatching { json.parseToJsonElement(raw) }.getOrNull() as? JsonObject ?: return null
        val attached = root.stringList("attached") ?: return null
        val rejected = root.stringList("rejected") ?: return null
        val addresses = root.stringList("addresses") ?: return null
        val routes = root.stringList("routes") ?: return null
        if (attached.size > 128 || rejected.size > 128 || addresses.size > 64 || routes.size > 128) return null
        val dns = when (val value = root["dns"]) {
            null -> null
            is JsonPrimitive -> if (value.contentOrNull == null) null else value.contentOrNull?.takeIf { it.length <= 64 }
            else -> return null
        }
        return TunBinding(
            attached = attached,
            rejected = rejected,
            addresses = addresses,
            routes = routes,
            dns = dns,
        )
    }

    private fun JsonObject.stringList(key: String): List<String>? {
        val array = this[key] as? JsonArray ?: return null
        val output = ArrayList<String>(array.size)
        for (element in array) {
            val primitive = element as? JsonPrimitive ?: return null
            if (!primitive.isString) return null
            val value = primitive.contentOrNull ?: return null
            if (value.length > 256) return null
            output += value
        }
        return output
    }
}
