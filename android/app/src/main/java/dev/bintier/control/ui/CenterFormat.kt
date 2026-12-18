package dev.bintier.control.ui

import dev.bintier.control.data.DeviceRoomInfo
import dev.bintier.control.data.DeviceInfo
import dev.bintier.control.data.FriendSharedRoom
import dev.bintier.control.data.RoomInfo
import dev.bintier.control.data.RoomInviteInfo
import dev.bintier.control.data.RoomMemberInfo
import dev.bintier.control.data.RoomServerGroupInfo
import dev.bintier.control.domain.isPendingShareRequest
import dev.bintier.control.domain.isReadOnlySharedRoom
import dev.bintier.control.domain.safeDisplayText
import java.time.OffsetDateTime
import java.time.format.DateTimeFormatter
import java.util.Locale
import java.util.TimeZone

fun roomDisplayName(room: RoomInfo): String =
    safeDisplayText(room.displayName, "未命名房间")

fun roomStatusLabel(room: RoomInfo): String = when {
    isPendingShareRequest(room) -> "待房主确认"
    isReadOnlySharedRoom(room) -> "只读共享"
    room.shared -> when (room.shareState) {
        "requested" -> "待房主确认"
        "pending" -> "同步中"
        "revoked" -> "已撤销"
        "left" -> "已退出"
        "active" -> if (room.joined) "已加入" else "同步中"
        else -> if (room.joined) "已加入" else "共享状态待同步"
    }
    room.joined -> "已加入"
    else -> "未加入"
}

fun roomOwnerLine(room: RoomInfo): String {
    val owner = safeDisplayText(room.ownerUsername, "未记录")
    return when {
        isPendingShareRequest(room) -> "加入申请等待房主确认"
        room.shared && room.invited -> "通过邀请加入 · 房主 $owner"
        room.shared -> "联系人共享 · 房主 $owner"
        else -> "归属当前账号管理"
    }
}

fun roomGroupLabel(group: RoomServerGroupInfo?): String {
    if (group == null) return "未绑定服务器组"
    val name = safeDisplayText(group.name, "未命名服务器组")
    val availability = if (group.available) "" else " · 当前不可用"
    return "$name · ${group.enabledNodeCount} 个节点$availability"
}

fun shareAccessLabel(access: String?): String = when (access) {
    "connect" -> "可加入组网"
    "view" -> "只读共享"
    else -> "访问级别未知"
}

fun shareStateLabel(state: String?): String = when (state) {
    "requested" -> "等待确认"
    "pending" -> "同步中"
    "active" -> "已生效"
    "revoked" -> "已撤销"
    "left" -> "已退出"
    else -> "状态待同步"
}

fun friendSharedRoomLabel(room: FriendSharedRoom): String =
    "${safeDisplayText(room.displayName, "未命名房间")} · ${shareAccessLabel(room.access)} · ${shareStateLabel(room.state)}"

fun friendDisplayName(raw: String): String = safeDisplayText(raw, "账号信息不可用")

fun friendMessageLabel(raw: String?): String = safeDisplayText(raw, "对方未填写验证留言")

fun memberKindLabel(kind: String): String = when (kind) {
    "device" -> "设备成员"
    "invite" -> "邀请码加入"
    "friend" -> "联系人共享"
    "request" -> "待确认申请"
    else -> "房间成员"
}

fun memberName(member: RoomMemberInfo): String =
    safeDisplayText(member.name.ifBlank { member.friendUsername }, "未命名成员")

fun memberNoteLabel(member: RoomMemberInfo): String =
    safeDisplayText(member.note, "未设置")

fun memberAddressLabel(member: RoomMemberInfo): String =
    member.fixedIpv4?.takeIf { it.isNotBlank() } ?: member.virtualIpv4?.takeIf { it.isNotBlank() } ?: "未分配"

fun inviteStatusLabel(
    invite: RoomInviteInfo,
    nowSeconds: Long = System.currentTimeMillis() / 1000,
): String = when {
    invite.revoked -> "已吊销"
    invite.maxUses > 0 && invite.usedCount >= invite.maxUses -> "已用尽"
    invite.expiresAt > 0 && invite.expiresAt <= nowSeconds -> "已过期"
    else -> "有效"
}

fun inviteUseStatusLabel(status: String): String = when (status) {
    "active" -> "已加入"
    "pending" -> "待确认"
    "rejected" -> "已拒绝"
    else -> "状态未知"
}

fun inviteUseShareStateLabel(state: String?): String = shareStateLabel(state)

fun inviteTimeLabel(invite: RoomInviteInfo): String {
    val formatted = formatTimestamp(invite.expiresAt)
    return if (formatted.isBlank()) "到期时间未记录" else "有效至 $formatted"
}

fun deviceRoomKindLabel(kind: String): String = when (kind) {
    "member" -> "已加入"
    "shared" -> "共享"
    else -> "房间关联"
}

fun deviceRoomLabel(room: DeviceRoomInfo): String =
    "${safeDisplayText(room.displayName, "未命名房间")} · ${deviceRoomKindLabel(room.kind)}"

fun formatServerTimestamp(
    raw: String?,
    fallback: String = "未记录",
    timeZone: TimeZone = TimeZone.getDefault(),
): String {
    val value = raw?.trim().orEmpty()
    if (value.isEmpty()) return fallback
    val parsed = runCatching {
        OffsetDateTime.parse(value)
            .atZoneSameInstant(timeZone.toZoneId())
            .format(
                DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm", Locale.SIMPLIFIED_CHINESE),
            )
    }.getOrNull()
    return parsed?.takeIf { safeDisplayText(it, fallback) == it } ?: fallback
}

fun deviceOsLabel(raw: String?, fallback: String = "未记录"): String {
    val value = safeDisplayText(raw, fallback)
        .replace(Regex("\\s+"), " ")
        .trim()
    if (value.isEmpty() || value == fallback) return fallback
    if (value.equals("unknown", ignoreCase = true) || value == "未知") return fallback
    return value.replace(Regex("\\s+(unknown|未知|版本未知)$", RegexOption.IGNORE_CASE), "")
        .trim()
        .ifEmpty { fallback }
}

fun memberLastSeenLabel(member: RoomMemberInfo): String = formatServerTimestamp(member.lastSeen)

fun deviceLastSeenLabel(device: DeviceInfo): String =
    formatServerTimestamp(device.lastSeenTime)

fun blockedTimestampLabel(raw: String?): String = formatServerTimestamp(raw)

fun inviteUseDisplayName(username: String): String =
    safeDisplayText(username, "账号信息不可用")

fun inviteUseDeviceName(deviceName: String): String =
    safeDisplayText(deviceName, "设备信息不可用")
