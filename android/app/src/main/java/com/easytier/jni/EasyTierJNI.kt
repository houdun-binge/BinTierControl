package com.easytier.jni

fun interface ConfigServerEventCallback {
    fun onEvent(eventJson: String)
}

object EasyTierJNI {
    @JvmStatic external fun setTunFd(instanceName: String, fd: Int): Int

    @JvmStatic
    external fun startConfigServerClient(
        url: String,
        hostname: String?,
        machineId: String,
        secureMode: Boolean,
        callback: ConfigServerEventCallback?,
    ): Int

    @JvmStatic external fun stopConfigServerClient(): Int

    @JvmStatic external fun isConfigServerClientConnected(): Boolean

    @JvmStatic external fun collectNetworkInfos(maxLength: Int): String?

    @JvmStatic external fun getSharedTunConfig(instanceNames: Array<String>): String?

    @JvmStatic external fun attachSharedTunFd(instanceNames: Array<String>, fd: Int): String?

    @JvmStatic external fun detachSharedTunFd(): Int
}
