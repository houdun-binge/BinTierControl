package dev.bintier.control.domain

import dev.bintier.control.data.BlockedDeviceInfo
import dev.bintier.control.data.DeviceInfo
import dev.bintier.control.data.RoomInfo
import dev.bintier.control.data.RoomMemberInfo
import dev.bintier.control.data.RoomMembersInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CenterPolicyTest {
    @Test
    fun readOnlySharedRoomFailsClosedForUnknownOrViewAccess() {
        assertTrue(isReadOnlySharedRoom(RoomInfo(shared = true, shareAccess = "view")))
        assertTrue(isReadOnlySharedRoom(RoomInfo(shared = true, shareAccess = null)))
        assertFalse(isReadOnlySharedRoom(RoomInfo(shared = true, shareAccess = "connect")))
        assertFalse(isReadOnlySharedRoom(RoomInfo(shared = false, shareAccess = "view")))
    }

    @Test
    fun pendingRequestsAreSeparatedFromVisibleMembers() {
        val info = RoomMembersInfo(
            members = listOf(
                RoomMemberInfo(key = "device:1", name = "甲", kind = "device"),
                RoomMemberInfo(key = "share:1", name = "乙", kind = "friend"),
                RoomMemberInfo(
                    key = "request:1",
                    name = "隐藏申请人",
                    virtualIpv4 = "10.0.0.8",
                    kind = "request",
                    shareState = "requested",
                    shareId = "share-1",
                ),
            ),
        )

        assertEquals(2, visibleMembers(info).size)
        assertEquals(1, pendingMembers(info).size)
        assertFalse(visibleMembers(info).any { it.kind == "request" })
    }

    @Test
    fun readOnlyMemberDetailsAndEditingAreDeniedAtRenderLayer() {
        val room = RoomInfo(shared = true, shareAccess = "view")
        val member = RoomMemberInfo(
            name = "成员",
            virtualIpv4 = "10.0.0.9",
            os = "Linux",
            note = "不应展示",
            editable = true,
            shareAccess = "view",
            kind = "friend",
        )

        assertFalse(canShowMemberDetails(room, member))
        assertFalse(canEditMember(room, member, canManage = true))
        assertFalse(
            canShowMemberDetails(
                RoomInfo(shared = false),
                member.copy(shareAccess = "view"),
            ),
        )
    }

    @Test
    fun currentDeviceAndCurrentMemberCannotBeRemovedOrBlocked() {
        assertFalse(canRemoveOrBlockDevice(DeviceInfo(machineId = "self", isSelf = true)))
        assertTrue(canRemoveOrBlockDevice(DeviceInfo(machineId = "other", isSelf = false)))

        val room = RoomInfo(shared = false)
        val selfMember = RoomMemberInfo(
            key = "device:self",
            kind = "device",
            isSelf = true,
            removable = true,
        )
        val otherMember = selfMember.copy(key = "device:other", isSelf = false)
        assertFalse(canRemoveRoomDevice(room, selfMember, canManage = true))
        assertTrue(canRemoveRoomDevice(room, otherMember, canManage = true))
        assertFalse(canRemoveRoomDevice(room, otherMember, canManage = false))
    }

    @Test
    fun roomMemberRemovalRequiresManageableActiveNonSelfMember() {
        val ownedRoom = RoomInfo(shared = false, joined = true, isOwner = true)
        val member = RoomMemberInfo(
            key = "device:other",
            kind = "device",
            removable = true,
            isSelf = false,
        )
        assertTrue(canRemoveRoomMember(ownedRoom, member, canManage = true))
        assertFalse(canRemoveRoomMember(ownedRoom, member, canManage = false))
        assertFalse(canRemoveRoomMember(ownedRoom, member.copy(isSelf = true), canManage = true))
        assertFalse(canRemoveRoomMember(ownedRoom, member.copy(removable = false), canManage = true))
        assertFalse(
            canRemoveRoomMember(
                ownedRoom,
                member.copy(kind = "request", shareState = "requested"),
                canManage = true,
            ),
        )
        assertFalse(
            canRemoveRoomMember(
                RoomInfo(shared = true, shareAccess = "view"),
                member,
                canManage = true,
            ),
        )
        assertFalse(
            canRemoveRoomMember(
                RoomInfo(shared = true, shareState = "requested", shareAccess = "connect"),
                member,
                canManage = true,
            ),
        )
    }

    @Test
    fun displayNamesFallbackAndSensitiveTextIsSanitized() {
        assertEquals(
            "会议室终端",
            deviceDisplayName(DeviceInfo(alias = " ", hostname = "会议室终端", name = "fallback")),
        )
        assertEquals(
            "会议室终端",
            deviceDisplayName(
                DeviceInfo(
                    alias = "tcp://203.0.113.10:11010",
                    hostname = "会议室终端",
                ),
            ),
        )
        assertEquals("未命名设备", deviceDisplayName(DeviceInfo()))
        assertEquals(
            "未命名设备",
            deviceDisplayName(DeviceInfo(alias = "network_secret=abc", hostname = "10.0.0.2")),
        )
        assertEquals("未命名设备", blockedDeviceDisplayName(BlockedDeviceInfo(hostname = " ")))
        assertEquals(
            "未命名设备",
            blockedDeviceDisplayName(BlockedDeviceInfo(hostname = "tcp://203.0.113.10:11010")),
        )
        assertEquals(
            "文本不可显示",
            safeDisplayText("tcp://203.0.113.10:11010 network_secret=abc", "文本不可显示"),
        )
    }

    @Test
    fun roomMemberNoteAliasAndFriendMessageLimitsMatchCenter() {
        assertNull(validateRoomName("研发协作室"))
        assertNotNull(validateRoomName(" "))
        assertNotNull(validateRoomName("房".repeat(41)))
        assertNull(validateMemberNote("值班终端"))
        assertNotNull(validateMemberNote("备".repeat(61)))
        assertNull(validateDeviceAlias(""))
        assertNotNull(validateDeviceAlias("设".repeat(65)))
        assertNull(validateFriendMessage("请接受协作申请"))
        assertNotNull(validateFriendMessage("留".repeat(121)))
        assertNotNull(validateInviteCode(" "))
        assertEquals(24, validateInviteHours("24").first)
        assertNotNull(validateInviteHours("169").second)
        assertEquals(50, validateInviteMaxUses("50").first)
        assertNotNull(validateInviteMaxUses("0").second)
    }

    @Test
    fun fixedIpv4ValidatesFormatAndRoomHostRange() {
        assertEquals("虚拟 IP 格式不正确，请填写 IPv4 地址", validateFixedIpv4("10.144.1.999", "10.144.1.0/24"))
        assertNotNull(validateFixedIpv4("10.144.1.1", "10.144.1.0/24"))
        assertNotNull(validateFixedIpv4("10.144.1.0", "10.144.1.0/24"))
        assertNotNull(validateFixedIpv4("10.144.1.255", "10.144.1.0/24"))
        assertNull(validateFixedIpv4("10.144.1.2", "10.144.1.0/24"))
        assertNull(validateFixedIpv4("10.144.1.254", "10.144.1.0/24"))
        assertNull(validateFixedIpv4("", "10.144.1.0/24"))
        assertNotNull(validateFixedIpv4("10.144.1.2", "10.144.1.0/31"))
        assertNotNull(validateFixedIpv4("10.144.1.2", null))
    }

    @Test
    fun onlyJoinedNonPendingNonReadOnlyRoomsCanStartTunnel() {
        assertTrue(canConnectRoom(RoomInfo(joined = true)))
        assertTrue(
            canConnectRoom(
                RoomInfo(
                    joined = true,
                    shared = true,
                    shareState = "active",
                    shareAccess = "connect",
                ),
            ),
        )
        assertFalse(canConnectRoom(RoomInfo(joined = false)))
        assertFalse(
            canConnectRoom(
                RoomInfo(
                    joined = true,
                    shared = true,
                    shareState = "requested",
                    shareAccess = "connect",
                ),
            ),
        )
        assertFalse(
            canConnectRoom(
                RoomInfo(
                    joined = true,
                    shared = true,
                    shareState = "active",
                    shareAccess = "view",
                ),
            ),
        )
    }
}
