package dev.bintier.control.data

import dev.bintier.control.network.NetworkCenterGateway

sealed interface RestoreOutcome {
    data class Verified(val token: String, val profile: Profile) : RestoreOutcome
    data class SignedOut(val message: String? = null) : RestoreOutcome
    data class Unverified(val message: String) : RestoreOutcome
}

class CenterRepository(
    private val gateway: CenterGateway,
    private val store: SessionStore,
) : NetworkCenterGateway {
    private val sessionLock = Any()
    private var memoryToken: String? = null

    suspend fun restore(): RestoreOutcome {
        val token = synchronized(sessionLock) {
            memoryToken ?: store.readToken()?.takeIf { it.isNotBlank() }?.also { memoryToken = it }
        }
        if (token.isNullOrBlank()) return RestoreOutcome.SignedOut()
        return when (val result = gateway.profile(token)) {
            is ApiResult.Success -> RestoreOutcome.Verified(token, result.value)
            is ApiResult.Failure -> {
                if (result.kind == ApiErrorKind.UNAUTHORIZED || result.kind == ApiErrorKind.FORBIDDEN) {
                    invalidateIfCurrent(token)
                    RestoreOutcome.SignedOut("登录会话已失效，请重新登录。")
                } else {
                    RestoreOutcome.Unverified(result.message)
                }
            }
        }
    }

    suspend fun signIn(
        username: String,
        password: String,
        machineId: String,
        remember: Boolean,
    ): ApiResult<SessionPayload> = acceptSession(gateway.login(username.trim(), password, machineId), remember)

    suspend fun register(
        username: String,
        password: String,
        machineId: String,
        remember: Boolean,
    ): ApiResult<SessionPayload> = acceptSession(gateway.register(username.trim(), password, machineId), remember)

    suspend fun loadProfile(token: String): ApiResult<Profile> = gateway.profile(token)

    override suspend fun centerInfo(token: String): ApiResult<CenterInfo> = gateway.centerInfo(token)

    suspend fun rooms(token: String, machineId: String): ApiResult<List<RoomInfo>> =
        gateway.rooms(token, machineId)

    override suspend fun syncHostname(
        token: String,
        machineId: String,
    ): ApiResult<HostnameSyncOutcome> = gateway.syncHostname(token, machineId)

    suspend fun createRoom(
        token: String,
        machineId: String,
        displayName: String,
        serverGroupId: String,
    ): ApiResult<RoomInfo> = gateway.createRoom(token, machineId, displayName, serverGroupId)

    suspend fun renameRoom(
        token: String,
        roomId: String,
        machineId: String,
        displayName: String,
    ): ApiResult<RoomInfo> = gateway.renameRoom(token, roomId, machineId, displayName)

    suspend fun deleteRoom(token: String, roomId: String): ApiResult<Boolean> =
        gateway.deleteRoom(token, roomId)

    suspend fun joinRoom(token: String, roomId: String, machineId: String): ApiResult<RoomInfo> =
        gateway.joinRoom(token, roomId, machineId)

    suspend fun leaveRoom(token: String, roomId: String, machineId: String): ApiResult<RoomInfo> =
        gateway.leaveRoom(token, roomId, machineId)

    suspend fun redeemInvite(token: String, code: String, machineId: String): ApiResult<RoomInfo> =
        gateway.redeemInvite(token, code, machineId)

    suspend fun rotateRoomSecret(token: String, roomId: String): ApiResult<RotateSecretOutcome> =
        gateway.rotateRoomSecret(token, roomId)

    suspend fun roomMembers(
        token: String,
        roomId: String,
        machineId: String,
    ): ApiResult<RoomMembersInfo> = gateway.roomMembers(token, roomId, machineId)

    suspend fun updateRoomMember(
        token: String,
        roomId: String,
        memberKey: String,
        virtualIpv4: String,
        note: String,
    ): ApiResult<SyncCountOutcome> =
        gateway.updateRoomMember(token, roomId, memberKey, virtualIpv4, note)

    suspend fun removeRoomMember(
        token: String,
        roomId: String,
        memberKey: String,
    ): ApiResult<Boolean> = gateway.removeRoomMember(token, roomId, memberKey)

    suspend fun createInvite(
        token: String,
        roomId: String,
        expiresHours: Int,
        maxUses: Int,
        requiresApproval: Boolean,
    ): ApiResult<CreatedRoomInvite> =
        gateway.createInvite(token, roomId, expiresHours, maxUses, requiresApproval)

    suspend fun listInvites(token: String, roomId: String): ApiResult<List<RoomInviteInfo>> =
        gateway.listInvites(token, roomId)

    suspend fun revokeInvite(
        token: String,
        roomId: String,
        inviteId: String,
    ): ApiResult<Boolean> = gateway.revokeInvite(token, roomId, inviteId)

    suspend fun inviteUses(
        token: String,
        roomId: String,
        inviteId: String,
    ): ApiResult<List<InviteUseInfo>> = gateway.inviteUses(token, roomId, inviteId)

    suspend fun approveRoomShare(
        token: String,
        roomId: String,
        shareId: String,
    ): ApiResult<SyncCountOutcome> = gateway.approveRoomShare(token, roomId, shareId)

    suspend fun rejectRoomShare(
        token: String,
        roomId: String,
        shareId: String,
    ): ApiResult<Boolean> = gateway.rejectRoomShare(token, roomId, shareId)

    suspend fun resyncRoomShares(token: String, roomId: String): ApiResult<ShareResyncOutcome> =
        gateway.resyncRoomShares(token, roomId)

    suspend fun friends(token: String, machineId: String): ApiResult<FriendsInfo> =
        gateway.friends(token, machineId)

    suspend fun sendFriendRequest(
        token: String,
        username: String,
        message: String?,
    ): ApiResult<FriendsInfo> = gateway.sendFriendRequest(token, username, message)

    suspend fun respondFriendRequest(
        token: String,
        requestId: Long,
        accept: Boolean,
    ): ApiResult<FriendsInfo> = gateway.respondFriendRequest(token, requestId, accept)

    suspend fun removeFriend(token: String, friendUserId: Long): ApiResult<FriendsInfo> =
        gateway.removeFriend(token, friendUserId)

    suspend fun shareRoom(
        token: String,
        roomId: String,
        friendUserId: Long,
        access: String,
    ): ApiResult<FriendsInfo> = gateway.shareRoom(token, roomId, friendUserId, access)

    suspend fun unshareRoom(
        token: String,
        roomId: String,
        friendUserId: Long,
    ): ApiResult<FriendsInfo> = gateway.unshareRoom(token, roomId, friendUserId)

    override suspend fun devices(token: String, machineId: String): ApiResult<List<DeviceInfo>> =
        gateway.devices(token, machineId)

    suspend fun renameDevice(
        token: String,
        machineId: String,
        alias: String,
    ): ApiResult<DeviceAliasOutcome> = gateway.renameDevice(token, machineId, alias)

    suspend fun removeDevice(
        token: String,
        machineId: String,
        block: Boolean,
        currentMachineId: String,
    ): ApiResult<Boolean> = gateway.removeDevice(token, machineId, block, currentMachineId)

    suspend fun blockedDevices(token: String): ApiResult<List<BlockedDeviceInfo>> =
        gateway.blockedDevices(token)

    suspend fun unblockDevice(token: String, machineId: String): ApiResult<Boolean> =
        gateway.unblockDevice(token, machineId)

    fun detachSession(): String? {
        synchronized(sessionLock) {
            val token = memoryToken
            clearLocal()
            return token
        }
    }

    suspend fun logoutRemote(token: String) {
        gateway.logout(token)
    }

    suspend fun signOut() {
        val token = detachSession()
        if (!token.isNullOrBlank()) gateway.logout(token)
    }

    fun forgetRememberedSession() {
        clearLocal()
    }

    fun invalidateIfCurrent(token: String): Boolean = synchronized(sessionLock) {
        if (memoryToken != token) return@synchronized false
        clearLocal()
        true
    }

    private fun acceptSession(result: ApiResult<SessionPayload>, remember: Boolean): ApiResult<SessionPayload> {
        if (result !is ApiResult.Success) return result
        synchronized(sessionLock) {
            memoryToken = result.value.token
            if (remember) store.saveToken(result.value.token) else store.clear()
        }
        return result
    }

    private fun clearLocal() {
        synchronized(sessionLock) {
            memoryToken = null
            store.clear()
        }
    }
}

