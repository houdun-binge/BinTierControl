package dev.bintier.control

import android.app.Application
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import dev.bintier.control.data.AndroidDeviceIdentityStore
import dev.bintier.control.data.CenterApiClient
import dev.bintier.control.data.CenterEventStream
import dev.bintier.control.data.CenterRepository
import dev.bintier.control.data.DeviceIdentityStore
import dev.bintier.control.data.KeystoreSessionStore
import dev.bintier.control.data.ThemePreferenceStore
import dev.bintier.control.network.AndroidVpnGateway
import dev.bintier.control.network.JniEasyTierBridge
import dev.bintier.control.network.TunnelNetworkController
import dev.bintier.control.network.TunnelVpnService
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob

class AppContainer(application: Application) {
    val identity: DeviceIdentityStore = AndroidDeviceIdentityStore(application)
    val themeStore = ThemePreferenceStore(application)
    val repository: CenterRepository = CenterRepository(
        gateway = CenterApiClient(BuildConfig.CENTER_SERVER),
        store = KeystoreSessionStore(application),
    )
    val eventStream = CenterEventStream(BuildConfig.CENTER_SERVER)
    private val networkScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    val networkController = TunnelNetworkController(
        scope = networkScope,
        gateway = repository,
        bridge = JniEasyTierBridge(),
        vpnGateway = AndroidVpnGateway(application),
        identity = identity,
    )
}

class BinTierControlApplication : Application() {
    lateinit var container: AppContainer
    private var networkCallback: ConnectivityManager.NetworkCallback? = null

    override fun onCreate() {
        super.onCreate()
        container = AppContainer(this)
        TunnelVpnService.ensureNotificationChannel(this)
        val connectivityManager = getSystemService(ConnectivityManager::class.java) ?: return
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                container.networkController.onNetworkChanged()
            }

            override fun onLost(network: Network) {
                container.networkController.onNetworkChanged()
            }
        }
        val request = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            .build()
        runCatching {
            connectivityManager.registerNetworkCallback(request, callback)
            networkCallback = callback
        }
    }
}
