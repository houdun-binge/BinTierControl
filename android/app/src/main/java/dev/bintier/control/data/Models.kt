package dev.bintier.control.data

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class CredentialsRequest(
    val username: String,
    val password: String,
    @SerialName("machine_id") val machineId: String,
) {
    override fun toString(): String = "CredentialsRequest(username=$username, password=<redacted>, machineId=<redacted>)"
}

@Serializable
class SessionPayload(
    val token: String,
    val username: String,
    @SerialName("is_admin") val isAdmin: Boolean = false,
) {
    override fun toString(): String = "SessionPayload(username=$username, isAdmin=$isAdmin)"
}

@Serializable
data class ServerGroup(
    @SerialName("group_id") val groupId: String = "",
    val name: String = "",
    val description: String = "",
    @SerialName("enabled_node_count") val enabledNodeCount: Long = 0,
    val available: Boolean = false,
)

@Serializable
data class ProfileTier(
    @SerialName("tier_id") val tierId: String = "",
    val name: String = "",
    val description: String = "",
    @SerialName("max_owned_rooms") val maxOwnedRooms: Long = 0,
    @SerialName("max_room_members") val maxRoomMembers: Long = 0,
    @SerialName("allow_all_server_groups") val allowAllServerGroups: Boolean = false,
    @SerialName("upload_bps") val uploadBps: Long? = null,
    @SerialName("download_bps") val downloadBps: Long? = null,
    @SerialName("quota_bytes") val quotaBytes: Long? = null,
    @SerialName("quota_period") val quotaPeriod: String? = null,
)

@Serializable
data class CenterInfo(
    val username: String = "",
    @SerialName("config_server") val configServer: String = "",
    @SerialName("kernel_version") val kernelVersion: String = "",
) {
    override fun toString(): String = "CenterInfo(username=$username, kernelVersion=$kernelVersion)"
}

@Serializable
data class Profile(
    val username: String = "",
    @SerialName("is_admin") val isAdmin: Boolean = false,
    @SerialName("registered_at") val registeredAt: String? = null,
    @SerialName("owned_rooms") val ownedRooms: Long = 0,
    @SerialName("effective_max_owned_rooms") val effectiveMaxOwnedRooms: Long = 0,
    @SerialName("room_remaining") val roomRemaining: Long = 0,
    @SerialName("room_limit_source") val roomLimitSource: String = "",
    val tier: ProfileTier = ProfileTier(),
    @SerialName("tier_expires_at") val tierExpiresAt: Long? = null,
    @SerialName("server_groups") val serverGroups: List<ServerGroup> = emptyList(),
)

@Serializable
data class RoomServerGroupInfo(
    @SerialName("group_id") val groupId: String = "",
    val name: String = "",
    @SerialName("enabled_node_count") val enabledNodeCount: Long = 0,
    val available: Boolean = false,
    @SerialName("config_generation") val configGeneration: String = "",
    @SerialName("config_synced") val configSynced: Boolean = true,
)

@Serializable
data class RoomInfo(
    @SerialName("network_id") val networkId: String = "",
    @SerialName("display_name") val displayName: String = "",
    @SerialName("network_name") val networkName: String = "",
    @SerialName("networking_method") val networkingMethod: String = "",
    @SerialName("virtual_cidr") val virtualCidr: String? = null,
    @SerialName("virtual_ipv4") val virtualIpv4: String? = null,
    @SerialName("member_count") val memberCount: Long = 0,
    @SerialName("online_member_count") val onlineMemberCount: Long = 0,
    val joined: Boolean = false,
    val shared: Boolean = false,
    val invited: Boolean = false,
    @SerialName("is_owner") val isOwner: Boolean? = null,
    @SerialName("owner_username") val ownerUsername: String? = null,
    @SerialName("share_state") val shareState: String? = null,
    @SerialName("share_access") val shareAccess: String? = null,
    @SerialName("friend_share_count") val friendShareCount: Long = 0,
    @SerialName("friend_share_online_count") val friendShareOnlineCount: Long = 0,
    @SerialName("pending_request_count") val pendingRequestCount: Long = 0,
    @SerialName("sync_failed_count") val syncFailedCount: Long = 0,
    @SerialName("server_group") val serverGroup: RoomServerGroupInfo? = null,
) {
    override fun toString(): String = "RoomInfo(displayName=$displayName, joined=$joined, shared=$shared)"
}

@Serializable
data class RoomEnvelope(val room: RoomInfo = RoomInfo())

@Serializable
data class RoomListResponse(val rooms: List<RoomInfo> = emptyList())

@Serializable
data class RoomMemberInfo(
    val key: String = "",
    val name: String = "",
    @SerialName("virtual_ipv4") val virtualIpv4: String? = null,
    @SerialName("fixed_ipv4") val fixedIpv4: String? = null,
    val online: Boolean = false,
    val kind: String = "",
    @SerialName("is_self") val isSelf: Boolean = false,
    val removable: Boolean = false,
    @SerialName("friend_user_id") val friendUserId: Long? = null,
    @SerialName("friend_username") val friendUsername: String? = null,
    @SerialName("share_id") val shareId: String? = null,
    @SerialName("share_state") val shareState: String? = null,
    @SerialName("share_access") val shareAccess: String? = null,
    @SerialName("sync_failed") val syncFailed: Boolean = false,
    val os: String? = null,
    val version: String? = null,
    @SerialName("last_seen") val lastSeen: String? = null,
    val note: String? = null,
    val editable: Boolean = false,
) {
    override fun toString(): String = "RoomMemberInfo(name=$name, kind=$kind, online=$online)"
}

@Serializable
data class RoomMembersInfo(
    @SerialName("room_id") val roomId: String = "",
    @SerialName("can_manage") val canManage: Boolean = false,
    val members: List<RoomMemberInfo> = emptyList(),
)

@Serializable
data class OkOutcome(val ok: Boolean = false)

@Serializable
data class SyncCountOutcome(
    val ok: Boolean = false,
    @SerialName("sync_errors") val syncErrors: Long = 0,
)

@Serializable
data class HostnameSyncOutcome(
    val hostname: String = "",
    val checked: Long = 0,
    val updated: Long = 0,
    val failed: Long = 0,
) {
    override fun toString(): String =
        "HostnameSyncOutcome(checked=$checked, updated=$updated, failed=$failed)"
}

@Serializable
data class ShareResyncOutcome(
    val ok: Boolean = false,
    val synced: Long = 0,
    @SerialName("sync_errors") val syncErrors: Long = 0,
)

@Serializable
data class RotateSecretOutcome(
    val ok: Boolean = false,
    @SerialName("reconnect_required") val reconnectRequired: Boolean = false,
    @SerialName("shares_synced") val sharesSynced: Long = 0,
    @SerialName("share_errors") val shareErrors: Long = 0,
)

@Serializable
data class RoomInviteInfo(
    @SerialName("invite_id") val inviteId: String = "",
    @SerialName("network_id") val networkId: String = "",
    @SerialName("max_uses") val maxUses: Long = 0,
    @SerialName("used_count") val usedCount: Long = 0,
    @SerialName("expires_at") val expiresAt: Long = 0,
    val revoked: Boolean = false,
    @SerialName("requires_approval") val requiresApproval: Boolean = false,
    @SerialName("created_at") val createdAt: Long = 0,
)

@Serializable
data class RoomInviteListResponse(
    @SerialName("room_id") val roomId: String = "",
    val invites: List<RoomInviteInfo> = emptyList(),
)

@Serializable
data class CreatedRoomInvite(
    val invite: RoomInviteInfo = RoomInviteInfo(),
    val code: String = "",
) {
    override fun toString(): String = "CreatedRoomInvite(invite=$invite, code=<redacted>)"
}

@Serializable
data class InviteUseInfo(
    val username: String = "",
    @SerialName("device_name") val deviceName: String = "",
    val status: String = "",
    @SerialName("created_at") val createdAt: Long = 0,
    @SerialName("updated_at") val updatedAt: Long = 0,
    @SerialName("share_state") val shareState: String? = null,
)

@Serializable
data class InviteUsesResponse(val uses: List<InviteUseInfo> = emptyList())

@Serializable
data class InviteRevokeOutcome(
    val ok: Boolean = false,
    @SerialName("invite_id") val inviteId: String = "",
)

@Serializable
data class FriendSharedRoom(
    @SerialName("network_id") val networkId: String = "",
    @SerialName("display_name") val displayName: String = "",
    val state: String = "",
    val access: String = "connect",
)

@Serializable
data class FriendInfo(
    @SerialName("user_id") val userId: Long = 0,
    val username: String = "",
    val online: Boolean = false,
    @SerialName("device_count") val deviceCount: Long = 0,
    @SerialName("shared_rooms") val sharedRooms: List<FriendSharedRoom> = emptyList(),
)

@Serializable
data class FriendRequestInfo(
    @SerialName("request_id") val requestId: Long = 0,
    @SerialName("user_id") val userId: Long = 0,
    val username: String = "",
    val message: String? = null,
    @SerialName("created_at") val createdAt: Long = 0,
)

@Serializable
data class FriendsInfo(
    val friends: List<FriendInfo> = emptyList(),
    val incoming: List<FriendRequestInfo> = emptyList(),
    val outgoing: List<FriendRequestInfo> = emptyList(),
)

@Serializable
data class DeviceRoomInfo(
    @SerialName("network_id") val networkId: String = "",
    @SerialName("display_name") val displayName: String = "",
    @SerialName("virtual_ipv4") val virtualIpv4: String? = null,
    val kind: String = "",
)

@Serializable
data class DeviceInfo(
    @SerialName("machine_id") val machineId: String = "",
    val name: String = "",
    val alias: String? = null,
    val hostname: String? = null,
    val os: String? = null,
    val version: String? = null,
    val online: Boolean = false,
    @SerialName("is_self") val isSelf: Boolean = false,
    @SerialName("config_ready") val configReady: Boolean = true,
    @SerialName("last_seen_time") val lastSeenTime: String? = null,
    val rooms: List<DeviceRoomInfo> = emptyList(),
) {
    override fun toString(): String = "DeviceInfo(name=$name, online=$online, isSelf=$isSelf)"
}

@Serializable
data class DeviceListResponse(val devices: List<DeviceInfo> = emptyList())

@Serializable
data class BlockedDeviceInfo(
    val key: String = "",
    val hostname: String = "",
    @SerialName("blocked_time") val blockedTime: String = "",
    @SerialName("attempt_count") val attemptCount: Long = 0,
    @SerialName("last_attempt_time") val lastAttemptTime: String? = null,
) {
    override fun toString(): String = "BlockedDeviceInfo(hostname=$hostname, attemptCount=$attemptCount)"
}

@Serializable
data class BlockedDevicesResponse(val blocked: List<BlockedDeviceInfo> = emptyList())

@Serializable
data class DeviceAliasOutcome(
    val ok: Boolean = false,
    val alias: String? = null,
)

@Serializable
data class RoomCreateRequest(
    @SerialName("machine_id") val machineId: String,
    @SerialName("display_name") val displayName: String,
    @SerialName("server_group_id") val serverGroupId: String,
) {
    override fun toString(): String = "RoomCreateRequest(displayName=$displayName, serverGroupId=$serverGroupId)"
}

@Serializable
data class RoomRenameRequest(
    @SerialName("display_name") val displayName: String,
)

@Serializable
data class MachineRequest(
    @SerialName("machine_id") val machineId: String,
) {
    override fun toString(): String = "MachineRequest(machineId=<redacted>)"
}

@Serializable
data class InviteCreateRequest(
    @SerialName("expires_hours") val expiresHours: Int,
    @SerialName("max_uses") val maxUses: Int,
    @SerialName("requires_approval") val requiresApproval: Boolean,
)

@Serializable
data class InviteRedeemRequest(
    val code: String,
    @SerialName("machine_id") val machineId: String,
) {
    override fun toString(): String = "InviteRedeemRequest(code=<redacted>, machineId=<redacted>)"
}

@Serializable
data class MemberUpdateRequest(
    @SerialName("virtual_ipv4") val virtualIpv4: String,
    val note: String,
) {
    override fun toString(): String = "MemberUpdateRequest(virtualIpv4=<redacted>, note=<redacted>)"
}

@Serializable
data class FriendRequestCreate(
    val username: String,
    val message: String? = null,
)

@Serializable
data class FriendRespondRequest(val accept: Boolean)

@Serializable
data class RoomShareRequest(
    @SerialName("friend_user_id") val friendUserId: Long,
    val access: String,
)

@Serializable
data class DeviceAliasRequest(val alias: String)

@Serializable
data class DeviceRemoveRequest(
    val block: Boolean,
    @SerialName("current_machine_id") val currentMachineId: String,
) {
    override fun toString(): String = "DeviceRemoveRequest(block=$block, currentMachineId=<redacted>)"
}

