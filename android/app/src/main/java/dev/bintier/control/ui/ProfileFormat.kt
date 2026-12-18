package dev.bintier.control.ui

import dev.bintier.control.data.ProfileTier
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone

fun formatTimestamp(seconds: Long?, timeZone: TimeZone = TimeZone.getDefault()): String {
    if (seconds == null || seconds <= 0) return ""
    return SimpleDateFormat("yyyy-MM-dd HH:mm", Locale.SIMPLIFIED_CHINESE).apply {
        this.timeZone = timeZone
    }.format(Date(seconds * 1000))
}

fun formatBps(value: Long): String = when {
    value >= 1_000_000_000L -> String.format(Locale.US, "%.1f Gbps", value / 1_000_000_000.0)
    value >= 1_000_000L -> "${value / 1_000_000L} Mbps"
    value >= 1_000L -> "${value / 1_000L} Kbps"
    else -> "$value bps"
}

fun formatBytes(value: Long): String = when {
    value >= 1024L * 1024L * 1024L -> String.format(Locale.US, "%.1f GiB", value / (1024.0 * 1024.0 * 1024.0))
    value >= 1024L * 1024L -> "${value / (1024L * 1024L)} MiB"
    value >= 1024L -> "${value / 1024L} KiB"
    else -> "$value B"
}

fun quotaPeriodLabel(period: String?): String = when (period) {
    "daily" -> "每日"
    "monthly" -> "每月"
    else -> ""
}

fun tierRateRows(tier: ProfileTier): List<Pair<String, String>> {
    val rows = mutableListOf<Pair<String, String>>()
    tier.uploadBps?.let { rows += "上行速率上限" to formatBps(it) }
    tier.downloadBps?.let { rows += "下行速率上限" to formatBps(it) }
    tier.quotaBytes?.let {
        val period = quotaPeriodLabel(tier.quotaPeriod).ifEmpty { "周期" }
        rows += "${period}流量额度" to formatBytes(it)
    }
    return rows
}

fun tierExpiryLabel(epochSeconds: Long?, timeZone: TimeZone = TimeZone.getDefault()): String {
    val formatted = formatTimestamp(epochSeconds, timeZone)
    return if (formatted.isEmpty()) "由中心管理员长期分配" else "有效至 $formatted"
}

fun serverGroupScopeLabel(allowAll: Boolean, authorizedCount: Int): String = when {
    allowAll -> "全部可用服务器组"
    authorizedCount > 0 -> "$authorizedCount 个指定服务器组"
    else -> "当前未授权服务器组"
}

fun limitSourceLabel(source: String): String = if (source == "user") "管理员单独设置" else "由当前等级决定"

fun accountInitials(username: String): String {
    val compact = username.trim()
    if (compact.isEmpty()) return "BT"
    return if (compact.all { it.isLetterOrDigit() && it.code < 128 }) {
        compact.filter { it.isLetterOrDigit() }.take(2).uppercase().ifEmpty { "BT" }
    } else {
        compact.take(2).uppercase()
    }
}
