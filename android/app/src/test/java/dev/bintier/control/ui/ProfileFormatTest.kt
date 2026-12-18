package dev.bintier.control.ui

import dev.bintier.control.data.ProfileTier
import java.util.TimeZone
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ProfileFormatTest {
    private val utc = TimeZone.getTimeZone("UTC")

    @Test
    fun formatsTimestampsDeterministically() {
        assertEquals("", formatTimestamp(null, utc))
        assertEquals("", formatTimestamp(0, utc))
        assertEquals("2000-01-01 00:00", formatTimestamp(946684800, utc))
        assertEquals("有效至 2000-01-01 00:00", tierExpiryLabel(946684800, utc))
        assertEquals("由中心管理员长期分配", tierExpiryLabel(null, utc))
    }

    @Test
    fun formatsRatesAndBytes() {
        assertEquals("500 bps", formatBps(500))
        assertEquals("2 Kbps", formatBps(2_500))
        assertEquals("12 Mbps", formatBps(12_000_000))
        assertEquals("1.5 Gbps", formatBps(1_500_000_000))
        assertEquals("1.0 GiB", formatBytes(1024L * 1024L * 1024L))
        assertEquals("2 MiB", formatBytes(2L * 1024L * 1024L))
    }

    @Test
    fun rateRowsOmitUnsetValuesAndLabelPeriod() {
        val tier = ProfileTier(
            uploadBps = 1_000_000,
            quotaBytes = 2L * 1024L * 1024L * 1024L,
            quotaPeriod = "monthly",
        )
        val rows = tierRateRows(tier)
        assertTrue(rows.any { it.first == "上行速率上限" && it.second == "1 Mbps" })
        assertTrue(rows.any { it.first == "每月流量额度" && it.second == "2.0 GiB" })
        assertTrue(tierRateRows(ProfileTier()).isEmpty())
    }

    @Test
    fun formatsScopeAndInitials() {
        assertEquals("全部可用服务器组", serverGroupScopeLabel(true, 0))
        assertEquals("2 个指定服务器组", serverGroupScopeLabel(false, 2))
        assertEquals("当前未授权服务器组", serverGroupScopeLabel(false, 0))
        assertEquals("管理员单独设置", limitSourceLabel("user"))
        assertEquals("由当前等级决定", limitSourceLabel("tier"))
        assertEquals("AL", accountInitials("alice"))
        assertEquals("张李", accountInitials("张李明"))
        assertEquals("BT", accountInitials(""))
    }
}
