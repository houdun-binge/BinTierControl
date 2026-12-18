package dev.bintier.control.domain

import dev.bintier.control.data.BlockedDeviceInfo
import dev.bintier.control.data.DeviceInfo
import dev.bintier.control.data.Redactor
import dev.bintier.control.data.RoomInfo
import dev.bintier.control.data.RoomMemberInfo
import dev.bintier.control.data.RoomMembersInfo

const val ROOM_NAME_MAX_CHARS = 40
const val MEMBER_NOTE_MAX_CHARS = 60
const val DEVICE_ALIAS_MAX_CHARS = 64
const val FRIEND_MESSAGE_MAX_CHARS = 120
const val INVITE_CODE_MAX_CHARS = 128

fun isPendingShareRequest(room: RoomInfo): Boolean =
    room.shared && room.shareState == "requested"

fun isReadOnlySharedRoom(room: RoomInfo): Boolean =
    room.shared && room.shareAccess != "connect"

fun isRoomOwner(room: RoomInfo): Boolean =
    room.isOwner == true || (room.isOwner == null && !room.shared)

fun canConnectRoom(room: RoomInfo): Boolean =
    room.joined && !isPendingShareRequest(room) && !isReadOnlySharedRoom(room)

fun isPendingRequestMember(member: RoomMemberInfo): Boolean =
    member.kind == "request" || member.shareState == "requested"

fun isReadOnlyShareMember(member: RoomMemberInfo): Boolean =
    member.shareAccess != null && member.shareAccess != "connect"

fun visibleMembers(members: RoomMembersInfo?): List<RoomMemberInfo> =
    members?.members.orEmpty().filterNot(::isPendingRequestMember)

fun pendingMembers(members: RoomMembersInfo?): List<RoomMemberInfo> =
    members?.members.orEmpty().filter(::isPendingRequestMember)

fun canShowMemberDetails(room: RoomInfo, member: RoomMemberInfo): Boolean =
    !isReadOnlySharedRoom(room) &&
        !isPendingShareRequest(room) &&
        !isPendingRequestMember(member) &&
        !isReadOnlyShareMember(member)

fun canEditMember(room: RoomInfo, member: RoomMemberInfo, canManage: Boolean): Boolean =
    canManage && member.editable && canShowMemberDetails(room, member) && !isPendingRequestMember(member)

fun canRemoveRoomDevice(
    room: RoomInfo,
    member: RoomMemberInfo,
    canManage: Boolean,
): Boolean = canManage &&
    member.kind == "device" &&
    member.removable &&
    !member.isSelf &&
    canShowMemberDetails(room, member)

fun canRemoveRoomMember(
    room: RoomInfo,
    member: RoomMemberInfo,
    canManage: Boolean,
): Boolean = canManage &&
    member.removable &&
    !member.isSelf &&
    !isPendingRequestMember(member) &&
    !isReadOnlySharedRoom(room) &&
    !isPendingShareRequest(room)

fun canRemoveOrBlockDevice(device: DeviceInfo): Boolean = !device.isSelf

fun deviceDisplayName(device: DeviceInfo): String =
    listOf(device.alias, device.hostname, device.name)
        .firstNotNullOfOrNull { raw ->
            raw
                ?.trim()
                ?.takeIf { it.isNotEmpty() }
                ?.let { safeDisplayText(it, "") }
                ?.takeIf { it.isNotEmpty() }
        }
        ?: "未命名设备"

fun blockedDeviceDisplayName(device: BlockedDeviceInfo): String =
    safeDisplayText(device.hostname, "未命名设备")

fun safeDisplayText(raw: String?, fallback: String): String {
    val trimmed = raw?.trim().orEmpty()
    if (trimmed.isEmpty()) return fallback
    return Redactor.sanitizeMessage(trimmed, fallback)
}

fun validateRoomName(raw: String): String? {
    val name = raw.trim()
    if (name.isEmpty()) return "请输入房间名称"
    if (name.codePointCount(0, name.length) > ROOM_NAME_MAX_CHARS || name.any(Char::isISOControl)) {
        return "房间名称需为 1–$ROOM_NAME_MAX_CHARS 个可见字符"
    }
    return null
}

fun validateMemberNote(raw: String): String? {
    val note = raw.trim()
    if (note.isEmpty()) return null
    if (note.codePointCount(0, note.length) > MEMBER_NOTE_MAX_CHARS || note.any(Char::isISOControl)) {
        return "备注最多 $MEMBER_NOTE_MAX_CHARS 个字符，且不能包含控制字符"
    }
    return null
}

fun validateDeviceAlias(raw: String): String? {
    val alias = raw.trim()
    if (alias.codePointCount(0, alias.length) > DEVICE_ALIAS_MAX_CHARS || alias.any(Char::isISOControl)) {
        return "设备名称最多 $DEVICE_ALIAS_MAX_CHARS 个字符，且不能包含控制字符"
    }
    return null
}

fun validateFriendUsername(raw: String): String? =
    if (raw.trim().isEmpty()) "请输入中心账号名称" else null

fun validateFriendMessage(raw: String): String? {
    val message = raw.trim()
    if (message.codePointCount(0, message.length) > FRIEND_MESSAGE_MAX_CHARS || message.any(Char::isISOControl)) {
        return "验证留言最多 $FRIEND_MESSAGE_MAX_CHARS 个字符，且不能包含控制字符"
    }
    return null
}

fun validateInviteCode(raw: String): String? = when {
    raw.trim().isEmpty() -> "请输入邀请码"
    raw.trim().run { codePointCount(0, length) > INVITE_CODE_MAX_CHARS } -> "邀请码长度不正确"
    else -> null
}

fun validateInviteHours(raw: String): Pair<Int?, String?> {
    val value = raw.trim().toIntOrNull()
    return if (value == null || value !in 1..168) null to "有效期需为 1–168 小时" else value to null
}

fun validateInviteMaxUses(raw: String): Pair<Int?, String?> {
    val value = raw.trim().toIntOrNull()
    return if (value == null || value !in 1..50) null to "可用次数需为 1–50" else value to null
}

fun validateFixedIpv4(raw: String, virtualCidr: String?): String? {
    val value = raw.trim()
    if (value.isEmpty()) return null
    val address = parseIpv4(value) ?: return "虚拟 IP 格式不正确，请填写 IPv4 地址"
    val cidr = virtualCidr?.trim().orEmpty()
    if (cidr.isEmpty()) return "房间未配置可用网段，无法设置固定虚拟 IP"
    val pieces = cidr.split('/')
    if (pieces.size != 2) return "房间网段格式不正确，无法设置固定虚拟 IP"
    val base = parseIpv4(pieces[0]) ?: return "房间网段格式不正确，无法设置固定虚拟 IP"
    val prefix = pieces[1].toIntOrNull()?.takeIf { it in 0..32 }
        ?: return "房间网段格式不正确，无法设置固定虚拟 IP"
    if (prefix > 30) return "房间网段不支持固定虚拟 IP"
    val mask = if (prefix == 0) {
        0L
    } else {
        (0xFFFF_FFFFL shl (32 - prefix)) and 0xFFFF_FFFFL
    }
    val network = base and mask
    val broadcast = network or (mask.inv() and 0xFFFF_FFFFL)
    if (address <= network + 1 || address >= broadcast) {
        return "不能使用网络地址、网关地址或广播地址"
    }
    return null
}

internal fun parseIpv4(raw: String): Long? {
    val parts = raw.trim().split('.')
    if (parts.size != 4) return null
    var value = 0L
    for (part in parts) {
        if (part.isEmpty() || part.length > 3 || !part.all { it in '0'..'9' }) return null
        if (part.length > 1 && part.startsWith('0')) return null
        val octet = part.toIntOrNull() ?: return null
        if (octet !in 0..255) return null
        value = (value shl 8) or octet.toLong()
    }
    return value
}
