package dev.bintier.control.data

enum class ApiErrorKind {
    NETWORK,
    UNAUTHORIZED,
    FORBIDDEN,
    RATE_LIMITED,
    REJECTED,
    SERVER,
    PROTOCOL,
    CANCELLED,
}

sealed interface ApiResult<out T> {
    data class Success<T>(val value: T) : ApiResult<T>
    data class Failure(
        val kind: ApiErrorKind,
        val message: String,
        val status: Int? = null,
    ) : ApiResult<Nothing>
}

interface CenterGateway {
    suspend fun login(username: String, password: String, machineId: String): ApiResult<SessionPayload>
    suspend fun register(username: String, password: String, machineId: String): ApiResult<SessionPayload>
    suspend fun profile(token: String): ApiResult<Profile>
    suspend fun centerInfo(token: String): ApiResult<CenterInfo>
    suspend fun logout(token: String)
    suspend fun rooms(token: String, machineId: String): ApiResult<List<RoomInfo>>
    suspend fun syncHostname(token: String, machineId: String): ApiResult<HostnameSyncOutcome>
    suspend fun createRoom(
        token: String,
        machineId: String,
        displayName: String,
        serverGroupId: String,
    ): ApiResult<RoomInfo>
    suspend fun renameRoom(
        token: String,
        roomId: String,
        machineId: String,
        displayName: String,
    ): ApiResult<RoomInfo>
    suspend fun deleteRoom(token: String, roomId: String): ApiResult<Boolean>
    suspend fun joinRoom(token: String, roomId: String, machineId: String): ApiResult<RoomInfo>
    suspend fun leaveRoom(token: String, roomId: String, machineId: String): ApiResult<RoomInfo>
    suspend fun redeemInvite(token: String, code: String, machineId: String): ApiResult<RoomInfo>
    suspend fun rotateRoomSecret(token: String, roomId: String): ApiResult<RotateSecretOutcome>
    suspend fun roomMembers(token: String, roomId: String, machineId: String): ApiResult<RoomMembersInfo>
    suspend fun updateRoomMember(
        token: String,
        roomId: String,
        memberKey: String,
        virtualIpv4: String,
        note: String,
    ): ApiResult<SyncCountOutcome>
    suspend fun removeRoomMember(token: String, roomId: String, memberKey: String): ApiResult<Boolean>
    suspend fun createInvite(
        token: String,
        roomId: String,
        expiresHours: Int,
        maxUses: Int,
        requiresApproval: Boolean,
    ): ApiResult<CreatedRoomInvite>
    suspend fun listInvites(token: String, roomId: String): ApiResult<List<RoomInviteInfo>>
    suspend fun revokeInvite(token: String, roomId: String, inviteId: String): ApiResult<Boolean>
    suspend fun inviteUses(token: String, roomId: String, inviteId: String): ApiResult<List<InviteUseInfo>>
    suspend fun approveRoomShare(token: String, roomId: String, shareId: String): ApiResult<SyncCountOutcome>
    suspend fun rejectRoomShare(token: String, roomId: String, shareId: String): ApiResult<Boolean>
    suspend fun resyncRoomShares(token: String, roomId: String): ApiResult<ShareResyncOutcome>
    suspend fun friends(token: String, machineId: String): ApiResult<FriendsInfo>
    suspend fun sendFriendRequest(
        token: String,
        username: String,
        message: String?,
    ): ApiResult<FriendsInfo>
    suspend fun respondFriendRequest(
        token: String,
        requestId: Long,
        accept: Boolean,
    ): ApiResult<FriendsInfo>
    suspend fun removeFriend(token: String, friendUserId: Long): ApiResult<FriendsInfo>
    suspend fun shareRoom(
        token: String,
        roomId: String,
        friendUserId: Long,
        access: String,
    ): ApiResult<FriendsInfo>
    suspend fun unshareRoom(
        token: String,
        roomId: String,
        friendUserId: Long,
    ): ApiResult<FriendsInfo>
    suspend fun devices(token: String, machineId: String): ApiResult<List<DeviceInfo>>
    suspend fun renameDevice(token: String, machineId: String, alias: String): ApiResult<DeviceAliasOutcome>
    suspend fun removeDevice(
        token: String,
        machineId: String,
        block: Boolean,
        currentMachineId: String,
    ): ApiResult<Boolean>
    suspend fun blockedDevices(token: String): ApiResult<List<BlockedDeviceInfo>>
    suspend fun unblockDevice(token: String, machineId: String): ApiResult<Boolean>
}

interface SessionStore {
    fun readToken(): String?
    fun saveToken(token: String)
    fun clear()
}

interface DeviceIdentityStore {
    fun machineId(): String
}

val LocalDeviceIdentity = object : DeviceIdentityStore {
    override fun machineId(): String = "00000000-0000-4000-8000-000000000000"
}

