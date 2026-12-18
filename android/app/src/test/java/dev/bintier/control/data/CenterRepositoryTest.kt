package dev.bintier.control.data

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CenterRepositoryTest {
    @Test
    fun restoreWithoutStoredTokenStaysSignedOut() = runBlocking {
        val gateway = FakeGateway()
        val store = MemorySessionStore()
        val repository = CenterRepository(gateway, store)

        val outcome = repository.restore()

        assertTrue(outcome is RestoreOutcome.SignedOut)
        assertEquals(0, gateway.profileCalls)
    }

    @Test
    fun restoreVerifiedReturnsProfile() = runBlocking {
        val gateway = FakeGateway()
        val store = MemorySessionStore("saved-token")
        val repository = CenterRepository(gateway, store)

        val outcome = repository.restore()

        assertTrue(outcome is RestoreOutcome.Verified)
        outcome as RestoreOutcome.Verified
        assertEquals("alice", outcome.profile.username)
        assertEquals("saved-token", outcome.token)
        assertEquals(1, gateway.profileCalls)
    }

    @Test
    fun restoreUnauthorizedClearsSavedToken() = runBlocking {
        val gateway = FakeGateway().apply {
            profileResult = ApiResult.Failure(ApiErrorKind.UNAUTHORIZED, "已失效", 401)
        }
        val store = MemorySessionStore("expired-token")
        val repository = CenterRepository(gateway, store)

        val outcome = repository.restore()

        assertTrue(outcome is RestoreOutcome.SignedOut)
        assertNull(store.token)
        assertEquals(1, store.clearCalls)
    }

    @Test
    fun restoreNetworkFailureKeepsRememberedTokenButDoesNotVerify() = runBlocking {
        val gateway = FakeGateway().apply {
            profileResult = ApiResult.Failure(ApiErrorKind.NETWORK, "无法连接中心服务")
        }
        val store = MemorySessionStore("saved-token")
        val repository = CenterRepository(gateway, store)

        val outcome = repository.restore()

        assertTrue(outcome is RestoreOutcome.Unverified)
        assertEquals("saved-token", store.token)
        assertEquals(0, store.clearCalls)
    }

    @Test
    fun loginRememberPersistsToken() = runBlocking {
        val gateway = FakeGateway()
        val store = MemorySessionStore()
        val repository = CenterRepository(gateway, store)

        val result = repository.signIn(" alice ", "secret", "device", remember = true)

        assertTrue(result is ApiResult.Success)
        assertEquals("session-token", store.token)
        assertEquals("alice", gateway.lastUsername)
        assertEquals("device", gateway.lastMachineId)
    }

    @Test
    fun loginWithoutRememberClearsOldStoredToken() = runBlocking {
        val gateway = FakeGateway()
        val store = MemorySessionStore("old-token")
        val repository = CenterRepository(gateway, store)

        repository.signIn("alice", "secret", "device", remember = false)

        assertNull(store.token)
        assertEquals(1, store.clearCalls)
    }

    @Test
    fun failedLoginDoesNotReplaceStoredToken() = runBlocking {
        val gateway = FakeGateway().apply {
            loginResult = ApiResult.Failure(ApiErrorKind.UNAUTHORIZED, "用户名或密码错误", 401)
        }
        val store = MemorySessionStore("previous-token")
        val repository = CenterRepository(gateway, store)

        val result = repository.signIn("alice", "bad", "device", remember = false)

        assertTrue(result is ApiResult.Failure)
        assertEquals("previous-token", store.token)
    }

    @Test
    fun registerWithoutRememberDoesNotPersistToken() = runBlocking {
        val gateway = FakeGateway()
        val store = MemorySessionStore()
        val repository = CenterRepository(gateway, store)

        val result = repository.register("new-user", "secret", "device", remember = false)

        assertTrue(result is ApiResult.Success)
        assertNull(store.token)
        assertEquals("new-user", gateway.lastUsername)
    }

    @Test
    fun signOutClearsLocalStateAndSendsStoredSessionToken() = runBlocking {
        val gateway = FakeGateway()
        val store = MemorySessionStore("saved-token")
        val repository = CenterRepository(gateway, store)
        repository.restore()

        repository.signOut()

        assertNull(store.token)
        assertEquals(listOf("saved-token"), gateway.logoutTokens)
    }

    @Test
    fun invalidateIfCurrentOnlyClearsMatchingSession() = runBlocking {
        val gateway = FakeGateway()
        val store = MemorySessionStore("saved-token")
        val repository = CenterRepository(gateway, store)
        repository.restore()

        assertFalse(repository.invalidateIfCurrent("stale-token"))
        assertEquals("saved-token", store.token)

        assertTrue(repository.invalidateIfCurrent("saved-token"))
        assertNull(store.token)
        assertEquals(1, store.clearCalls)
    }

    private class MemorySessionStore(initial: String? = null) : SessionStore {
        var token: String? = initial
        var clearCalls = 0

        override fun readToken(): String? = token
        override fun saveToken(token: String) {
            this.token = token
        }
        override fun clear() {
            clearCalls += 1
            token = null
        }
    }

    private class FakeGateway : CenterGateway {
        var loginResult: ApiResult<SessionPayload> = ApiResult.Success(
            SessionPayload("session-token", "alice", false),
        )
        var registerResult: ApiResult<SessionPayload> = ApiResult.Success(
            SessionPayload("register-token", "new-user", false),
        )
        var profileResult: ApiResult<Profile> = ApiResult.Success(Profile(username = "alice"))
        var profileCalls = 0
        var lastUsername: String? = null
        var lastMachineId: String? = null
        val logoutTokens = mutableListOf<String>()

        override suspend fun login(username: String, password: String, machineId: String): ApiResult<SessionPayload> {
            lastUsername = username
            lastMachineId = machineId
            return loginResult
        }

        override suspend fun register(username: String, password: String, machineId: String): ApiResult<SessionPayload> {
            lastUsername = username
            lastMachineId = machineId
            return registerResult
        }

        override suspend fun profile(token: String): ApiResult<Profile> {
            profileCalls += 1
            return profileResult
        }

        override suspend fun centerInfo(token: String): ApiResult<CenterInfo> =
            unused()

        override suspend fun logout(token: String) {
            logoutTokens += token
        }

        override suspend fun rooms(token: String, machineId: String): ApiResult<List<RoomInfo>> =
            unused()

        override suspend fun syncHostname(
            token: String,
            machineId: String,
        ): ApiResult<HostnameSyncOutcome> = unused()

        override suspend fun createRoom(
            token: String,
            machineId: String,
            displayName: String,
            serverGroupId: String,
        ): ApiResult<RoomInfo> = unused()

        override suspend fun renameRoom(
            token: String,
            roomId: String,
            machineId: String,
            displayName: String,
        ): ApiResult<RoomInfo> = unused()

        override suspend fun deleteRoom(token: String, roomId: String): ApiResult<Boolean> = unused()

        override suspend fun joinRoom(
            token: String,
            roomId: String,
            machineId: String,
        ): ApiResult<RoomInfo> = unused()

        override suspend fun leaveRoom(
            token: String,
            roomId: String,
            machineId: String,
        ): ApiResult<RoomInfo> = unused()

        override suspend fun redeemInvite(
            token: String,
            code: String,
            machineId: String,
        ): ApiResult<RoomInfo> = unused()

        override suspend fun rotateRoomSecret(
            token: String,
            roomId: String,
        ): ApiResult<RotateSecretOutcome> = unused()

        override suspend fun roomMembers(
            token: String,
            roomId: String,
            machineId: String,
        ): ApiResult<RoomMembersInfo> = unused()

        override suspend fun updateRoomMember(
            token: String,
            roomId: String,
            memberKey: String,
            virtualIpv4: String,
            note: String,
        ): ApiResult<SyncCountOutcome> = unused()

        override suspend fun removeRoomMember(
            token: String,
            roomId: String,
            memberKey: String,
        ): ApiResult<Boolean> = unused()

        override suspend fun createInvite(
            token: String,
            roomId: String,
            expiresHours: Int,
            maxUses: Int,
            requiresApproval: Boolean,
        ): ApiResult<CreatedRoomInvite> = unused()

        override suspend fun listInvites(
            token: String,
            roomId: String,
        ): ApiResult<List<RoomInviteInfo>> = unused()

        override suspend fun revokeInvite(
            token: String,
            roomId: String,
            inviteId: String,
        ): ApiResult<Boolean> = unused()

        override suspend fun inviteUses(
            token: String,
            roomId: String,
            inviteId: String,
        ): ApiResult<List<InviteUseInfo>> = unused()

        override suspend fun approveRoomShare(
            token: String,
            roomId: String,
            shareId: String,
        ): ApiResult<SyncCountOutcome> = unused()

        override suspend fun rejectRoomShare(
            token: String,
            roomId: String,
            shareId: String,
        ): ApiResult<Boolean> = unused()

        override suspend fun resyncRoomShares(
            token: String,
            roomId: String,
        ): ApiResult<ShareResyncOutcome> = unused()

        override suspend fun friends(token: String, machineId: String): ApiResult<FriendsInfo> = unused()

        override suspend fun sendFriendRequest(
            token: String,
            username: String,
            message: String?,
        ): ApiResult<FriendsInfo> = unused()

        override suspend fun respondFriendRequest(
            token: String,
            requestId: Long,
            accept: Boolean,
        ): ApiResult<FriendsInfo> = unused()

        override suspend fun removeFriend(token: String, friendUserId: Long): ApiResult<FriendsInfo> =
            unused()

        override suspend fun shareRoom(
            token: String,
            roomId: String,
            friendUserId: Long,
            access: String,
        ): ApiResult<FriendsInfo> = unused()

        override suspend fun unshareRoom(
            token: String,
            roomId: String,
            friendUserId: Long,
        ): ApiResult<FriendsInfo> = unused()

        override suspend fun devices(token: String, machineId: String): ApiResult<List<DeviceInfo>> =
            unused()

        override suspend fun renameDevice(
            token: String,
            machineId: String,
            alias: String,
        ): ApiResult<DeviceAliasOutcome> = unused()

        override suspend fun removeDevice(
            token: String,
            machineId: String,
            block: Boolean,
            currentMachineId: String,
        ): ApiResult<Boolean> = unused()

        override suspend fun blockedDevices(token: String): ApiResult<List<BlockedDeviceInfo>> =
            unused()

        override suspend fun unblockDevice(token: String, machineId: String): ApiResult<Boolean> =
            unused()

        private fun <T> unused(): ApiResult<T> =
            ApiResult.Failure(ApiErrorKind.PROTOCOL, "测试未配置该接口")
    }
}

