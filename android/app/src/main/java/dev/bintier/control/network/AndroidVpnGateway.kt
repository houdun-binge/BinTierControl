package dev.bintier.control.network

import android.content.Context
import android.content.Intent
import androidx.core.content.ContextCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

class AndroidVpnGateway(context: Context) : VpnGateway {
    private val appContext = context.applicationContext

    override suspend fun showConnecting() {
        withContext(Dispatchers.Main.immediate) {
            ensureServiceStarted()
            awaitService()
        }
    }

    override suspend fun establish(spec: VpnSpec): Int? = withContext(Dispatchers.Main.immediate) {
        ensureServiceStarted()
        val service = awaitService() ?: return@withContext null
        runCatching { service.establish(spec) }.getOrNull()
    }

    override suspend fun showConnected() {
        withContext(Dispatchers.Main.immediate) {
            TunnelVpnService.active?.showConnected()
        }
    }

    override suspend fun close() {
        withContext(Dispatchers.Main.immediate) {
            val service = TunnelVpnService.active
            if (service != null) {
                service.shutdownNow()
            } else {
                appContext.stopService(Intent(appContext, TunnelVpnService::class.java))
            }
        }
    }

    private fun ensureServiceStarted() {
        if (TunnelVpnService.active != null) return
        val intent = Intent(appContext, TunnelVpnService::class.java)
        ContextCompat.startForegroundService(appContext, intent)
    }

    private suspend fun awaitService(): TunnelVpnService? = withTimeoutOrNull(SERVICE_START_TIMEOUT_MS) {
        while (TunnelVpnService.active == null) {
            delay(20)
        }
        TunnelVpnService.active
    }

    private companion object {
        const val SERVICE_START_TIMEOUT_MS = 4_000L
    }
}
