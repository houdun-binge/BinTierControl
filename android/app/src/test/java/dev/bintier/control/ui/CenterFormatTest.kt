package dev.bintier.control.ui

import dev.bintier.control.data.FriendSharedRoom
import dev.bintier.control.data.DeviceRoomInfo
import dev.bintier.control.data.RoomInfo
import dev.bintier.control.data.RoomInviteInfo
import dev.bintier.control.data.RoomServerGroupInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.TimeZone

class CenterFormatTest {
    @Test
    fun roomStatusPrioritizesPendingAndReadOnlyStates() {
        assertEquals(
            "待房主确认",
            roomStatusLabel(RoomInfo(shared = true, shareState = "requested", shareAccess = "connect")),
        )
        assertEquals(
            "只读共享",
            roomStatusLabel(RoomInfo(shared = true, shareState = "active", shareAccess = "view")),
        )
        assertEquals("已加入", roomStatusLabel(RoomInfo(joined = true, isOwner = true)))
        assertEquals("未加入", roomStatusLabel(RoomInfo(joined = false, isOwner = true)))
    }

    @Test
    fun sharedRoomAndFriendShareLabelsAreExplicit() {
        assertEquals("可加入组网", shareAccessLabel("connect"))
        assertEquals("只读共享", shareAccessLabel("view"))
        assertEquals("访问级别未知", shareAccessLabel("readonly"))
        assertEquals("等待确认", shareStateLabel("requested"))
        assertEquals(
            "研发房间 · 只读共享 · 已生效",
            friendSharedRoomLabel(
                FriendSharedRoom(
                    displayName = "研发房间",
                    access = "view",
                    state = "active",
                ),
            ),
        )
    }

    @Test
    fun inviteStatusUsesRevokedExhaustedExpiredThenActiveOrder() {
        val base = RoomInviteInfo(maxUses = 2, usedCount = 0, expiresAt = 1_000)
        assertEquals("已吊销", inviteStatusLabel(base.copy(revoked = true), nowSeconds = 500))
        assertEquals("已用尽", inviteStatusLabel(base.copy(usedCount = 2), nowSeconds = 500))
        assertEquals("已过期", inviteStatusLabel(base, nowSeconds = 1_000))
        assertEquals("有效", inviteStatusLabel(base, nowSeconds = 999))
        assertEquals("已加入", inviteUseStatusLabel("active"))
        assertEquals("状态未知", inviteUseStatusLabel("secret-looking-status"))
    }

    @Test
    fun serverGroupLabelUsesOnlySafeSummaryFields() {
        val label = roomGroupLabel(
            RoomServerGroupInfo(
                groupId = "g1",
                name = "华南节点",
                enabledNodeCount = 2,
                available = false,
            ),
        )
        assertEquals("华南节点 · 2 个节点 · 当前不可用", label)
        assertFalse(label.contains("://"))
        assertTrue(roomGroupLabel(null).contains("未绑定"))
    }

    @Test
    fun sensitiveServerTextNeverReachesDisplayLabel() {
        val label = roomDisplayName(
            RoomInfo(displayName = "tcp://203.0.113.10:11010 network_secret=abc"),
        )
        assertEquals("未命名房间", label)
        assertFalse(label.contains("203.0.113.10"))
    }

    @Test
    fun friendAndDeviceLabelsDoNotLeakSensitiveServerTextOrVirtualAddress() {
        assertEquals("账号信息不可用", friendDisplayName("machine_id=018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11"))
        assertEquals("对方未填写验证留言", friendMessageLabel(""))
        assertEquals(
            "对方未填写验证留言",
            friendMessageLabel("tcp://203.0.113.10:11010"),
        )

        val roomLabel = deviceRoomLabel(
            DeviceRoomInfo(
                networkId = "room-1",
                displayName = "研发房间",
                virtualIpv4 = "10.144.1.20",
                kind = "member",
            ),
        )
        assertEquals("研发房间 · 已加入", roomLabel)
        assertFalse(roomLabel.contains("10.144.1.20"))
        assertEquals("未记录", blockedTimestampLabel(" "))
        assertEquals("未记录", blockedTimestampLabel("https://center.example.com"))
    }

    @Test
    fun serverTimestampsAreHumanReadableAndRespectTimeZone() {
        val raw = "2026-12-17T19:01:50.627410300+08:00"
        assertEquals(
            "2026-12-17 19:01",
            formatServerTimestamp(raw, "未记录", TimeZone.getTimeZone("Asia/Shanghai")),
        )
        assertEquals(
            "2026-12-17 11:01",
            formatServerTimestamp(raw, "未记录", TimeZone.getTimeZone("UTC")),
        )
        assertEquals("未记录", formatServerTimestamp("not-a-timestamp"))
        assertEquals("未记录", formatServerTimestamp("tcp://203.0.113.10:11010"))
        assertTrue(blockedTimestampLabel(raw).matches(Regex("""\d{4}-\d{2}-\d{2} \d{2}:\d{2}""")))
    }

    @Test
    fun deviceOsLabelsHideUnknownVersionNoise() {
        assertEquals("Windows", deviceOsLabel("Windows unknown"))
        assertEquals("Windows 11", deviceOsLabel("Windows 11"))
        assertEquals("Android 17", deviceOsLabel("Android 17"))
        assertEquals("未记录", deviceOsLabel("unknown"))
        assertEquals("未记录", deviceOsLabel("https://center.example.com"))
        assertEquals("未上报", deviceOsLabel(null, "未上报"))
    }
}
