package dev.bintier.control.network

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.VpnService
import android.os.Build
import android.os.Looper
import android.os.ParcelFileDescriptor
import androidx.core.app.NotificationCompat
import dev.bintier.control.BinTierControlApplication
import dev.bintier.control.MainActivity
import dev.bintier.control.R

class TunnelVpnService : VpnService() {
    private var tunnel: ParcelFileDescriptor? = null

    override fun onCreate() {
        super.onCreate()
        active = this
        ensureNotificationChannel(this)
        startAsForeground(NOTIFICATION_CONNECTING)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        startAsForeground(if (tunnel == null) NOTIFICATION_CONNECTING else NOTIFICATION_CONNECTED)
        return START_NOT_STICKY
    }

    fun establish(spec: VpnSpec): Int? {
        check(Looper.myLooper() == Looper.getMainLooper())
        closeDescriptor()
        val builder = Builder()
            .setSession(SESSION_NAME)
            .setMtu(MTU)
            .setBlocking(false)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            builder.setMetered(false)
        }
        for (address in spec.addresses) {
            builder.addAddress(address.address, address.prefix)
        }
        for (route in spec.routes) {
            builder.addRoute(route.address, route.prefix)
        }
        for (dns in spec.dns) {
            builder.addDnsServer(dns)
        }
        runCatching { builder.addDisallowedApplication(packageName) }
        val descriptor = builder.establish() ?: return null
        tunnel = descriptor
        return descriptor.fd
    }

    fun showConnected() {
        check(Looper.myLooper() == Looper.getMainLooper())
        startAsForeground(NOTIFICATION_CONNECTED)
    }

    fun shutdownNow() {
        check(Looper.myLooper() == Looper.getMainLooper())
        closeDescriptor()
        if (active === this) active = null
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onRevoke() {
        val hadTunnel = tunnel != null
        closeDescriptor()
        if (active === this) active = null
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
        if (hadTunnel) {
            (application as? BinTierControlApplication)
                ?.container
                ?.networkController
                ?.onVpnRevoked()
        }
        super.onRevoke()
    }

    override fun onDestroy() {
        closeDescriptor()
        if (active === this) active = null
        super.onDestroy()
    }

    private fun closeDescriptor() {
        val current = tunnel
        tunnel = null
        runCatching { current?.close() }
    }

    private fun startAsForeground(text: String) {
        val notification = buildNotification(this, text)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE,
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    companion object {
        @Volatile
        var active: TunnelVpnService? = null
            private set

        private const val CHANNEL_ID = "bintier_tunnel"
        private const val NOTIFICATION_ID = 4101
        private const val SESSION_NAME = "BinTierControl"
        private const val MTU = 1380
        private const val NOTIFICATION_CONNECTING = "正在建立组网"
        private const val NOTIFICATION_CONNECTED = "组网已连接"

        fun ensureNotificationChannel(context: Context) {
            val manager = context.getSystemService(NotificationManager::class.java) ?: return
            if (manager.getNotificationChannel(CHANNEL_ID) != null) return
            val channel = NotificationChannel(
                CHANNEL_ID,
                "组网连接",
                NotificationManager.IMPORTANCE_LOW,
            ).apply {
                description = "显示分组网连接状态"
                setSound(null, null)
                enableVibration(false)
                setShowBadge(false)
            }
            manager.createNotificationChannel(channel)
        }

        private fun buildNotification(context: Context, text: String): Notification {
            ensureNotificationChannel(context)
            val intent = Intent(context, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            }
            val pendingIntent = PendingIntent.getActivity(
                context,
                0,
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            return NotificationCompat.Builder(context, CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_tunnel_notification)
                .setContentTitle("BinTierControl")
                .setContentText(text)
                .setContentIntent(pendingIntent)
                .setOngoing(true)
                .setSilent(true)
                .setOnlyAlertOnce(true)
                .setCategory(NotificationCompat.CATEGORY_SERVICE)
                .setPriority(NotificationCompat.PRIORITY_LOW)
                .build()
        }
    }
}
