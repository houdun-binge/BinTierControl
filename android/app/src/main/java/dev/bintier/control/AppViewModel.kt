package dev.bintier.control

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import dev.bintier.control.data.ApiErrorKind
import dev.bintier.control.data.ApiResult
import dev.bintier.control.data.BlockedDeviceInfo
import dev.bintier.control.data.DeviceInfo
import dev.bintier.control.data.EventStreamState
import dev.bintier.control.data.FriendsInfo
import dev.bintier.control.data.InviteUseInfo
import dev.bintier.control.data.Profile
import dev.bintier.control.data.RestoreOutcome
import dev.bintier.control.data.RoomInfo
import dev.bintier.control.data.RoomInviteInfo
import dev.bintier.control.data.RoomMembersInfo
import dev.bintier.control.data.ThemeMode
import dev.bintier.control.domain.AuthFieldErrors
import dev.bintier.control.domain.AuthMode
import dev.bintier.control.domain.AuthValidation
import dev.bintier.control.domain.canConnectRoom
import dev.bintier.control.domain.canEditMember
import dev.bintier.control.domain.canRemoveOrBlockDevice
import dev.bintier.control.domain.canRemoveRoomMember
import dev.bintier.control.domain.isPendingShareRequest
import dev.bintier.control.domain.isReadOnlySharedRoom
import dev.bintier.control.domain.isRoomOwner
import dev.bintier.control.domain.validateDeviceAlias
import dev.bintier.control.domain.validateFixedIpv4
import dev.bintier.control.domain.validateFriendMessage
import dev.bintier.control.domain.validateFriendUsername
import dev.bintier.control.domain.validateInviteCode
import dev.bintier.control.domain.validateMemberNote
import dev.bintier.control.domain.validateRoomName
import dev.bintier.control.network.RegistrationOutcome
import dev.bintier.control.network.TunnelPhase
import dev.bintier.control.network.TunnelUiState
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

enum class MainTab(val label: String) {
    HOME("概览"),
    ROOMS("房间"),
    CONTACTS("联系人"),
    DEVICES("设备"),
    ME("我"),
}

enum class SyncStatus {
    OFF,
    CONNECTING,
    CONNECTED,
    RECONNECTING,
    POLLING,
}

sealed interface GateState {
    data object Restoring : GateState
    data class RestoreBlocked(val message: String) : GateState
    data class SignedOut(val message: String? = null) : GateState
    data object SignedIn : GateState
}

data class ActionFeedback(
    val action: String,
    val serial: Long,
    val message: String,
)

data class RevealedInvite(
    val roomId: String,
    val code: String,
) {
    override fun toString(): String = "RevealedInvite(roomId=$roomId, code=<redacted>)"
}

data class RoomDetailUiState(
    val members: RoomMembersInfo? = null,
    val membersLoading: Boolean = false,
    val membersError: String? = null,
    val invites: List<RoomInviteInfo> = emptyList(),
    val invitesLoading: Boolean = false,
    val invitesError: String? = null,
    val inviteUses: List<InviteUseInfo> = emptyList(),
    val inviteUsesInviteId: String? = null,
    val inviteUsesLoading: Boolean = false,
    val inviteUsesError: String? = null,
)

data class AppUiState(
    val gate: GateState = GateState.Restoring,
    val authMode: AuthMode = AuthMode.LOGIN,
    val username: String = "",
    val password: String = "",
    val confirmPassword: String = "",
    val rememberLogin: Boolean = true,
    val authErrors: AuthFieldErrors = AuthFieldErrors(),
    val authError: String? = null,
    val authSubmitting: Boolean = false,
    val profile: Profile? = null,
    val profileLoading: Boolean = false,
    val profileError: String? = null,
    val activeTab: MainTab = MainTab.HOME,
    val themeMode: ThemeMode = ThemeMode.SYSTEM,
    val syncStatus: SyncStatus = SyncStatus.OFF,
    val logoutBusy: Boolean = false,
    val rooms: List<RoomInfo> = emptyList(),
    val roomsLoaded: Boolean = false,
    val roomsLoading: Boolean = false,
    val roomsError: String? = null,
    val roomBusyAction: String? = null,
    val roomActionError: String? = null,
    val roomActionResult: ActionFeedback? = null,
    val selectedRoomId: String? = null,
    val roomDetail: RoomDetailUiState = RoomDetailUiState(),
    val revealedInvite: RevealedInvite? = null,
    val friends: FriendsInfo? = null,
    val friendsLoaded: Boolean = false,
    val friendsLoading: Boolean = false,
    val friendsError: String? = null,
    val friendsBusyAction: String? = null,
    val friendsActionError: String? = null,
    val friendsActionResult: ActionFeedback? = null,
    val devices: List<DeviceInfo> = emptyList(),
    val blockedDevices: List<BlockedDeviceInfo> = emptyList(),
    val devicesLoaded: Boolean = false,
    val devicesLoading: Boolean = false,
    val devicesError: String? = null,
    val deviceBusyAction: String? = null,
    val deviceActionError: String? = null,
    val deviceActionResult: ActionFeedback? = null,
    val network: TunnelUiState = TunnelUiState(),
    val pendingVpnConsentRoomId: String? = null,
    val vpnConsentPromptSerial: Long = 0,
    val networkActionError: String? = null,
)

private data class DeviceSnapshot(
    val devices: List<DeviceInfo>,
    val blocked: List<BlockedDeviceInfo>,
)

class AppViewModel(application: Application) : AndroidViewModel(application) {
    private val container = (application as BinTierControlApplication).container
    private val repository = container.repository
    private val eventStream = container.eventStream
    private val identity = container.identity

    private val _uiState = MutableStateFlow(AppUiState(themeMode = container.themeStore.read()))
    val uiState: StateFlow<AppUiState> = _uiState.asStateFlow()

    private var sessionToken: String? = null
    private var syncJob: Job? = null
    private var pollingJob: Job? = null
    private var connectedOnce = false
    private var lastResumeRefreshMs = 0L
    private var feedbackSerial = 0L
    private var roomsGeneration = 0L
    private var friendsGeneration = 0L
    private var devicesGeneration = 0L
    private var roomDetailGeneration = 0L
    private var inviteUsesGeneration = 0L
    private val profileMutex = Mutex()

    init {
        viewModelScope.launch {
            container.networkController.state.collect { network ->
                _uiState.update { it.copy(network = network) }
            }
        }
        viewModelScope.launch {
            container.networkController.sessionExpired.collect { token ->
                invalidateSession(token)
            }
        }
        restoreSession()
    }

    fun onUsernameChange(value: String) {
        _uiState.update {
            it.copy(
                username = value,
                authErrors = it.authErrors.copy(username = null),
                authError = null,
            )
        }
    }

    fun onPasswordChange(value: String) {
        _uiState.update {
            it.copy(
                password = value,
                authErrors = it.authErrors.copy(password = null),
                authError = null,
            )
        }
    }

    fun onConfirmPasswordChange(value: String) {
        _uiState.update {
            it.copy(
                confirmPassword = value,
                authErrors = it.authErrors.copy(confirmPassword = null),
                authError = null,
            )
        }
    }

    fun switchAuthMode(mode: AuthMode) {
        if (_uiState.value.authMode == mode || _uiState.value.authSubmitting) return
        _uiState.update {
            it.copy(
                authMode = mode,
                password = "",
                confirmPassword = "",
                authErrors = AuthFieldErrors(),
                authError = null,
            )
        }
    }

    fun toggleRememberLogin() {
        if (_uiState.value.authSubmitting) return
        _uiState.update { it.copy(rememberLogin = !it.rememberLogin) }
    }

    fun submitAuth() {
        val current = _uiState.value
        if (current.authSubmitting) return
        val errors = AuthValidation.validate(
            mode = current.authMode,
            username = current.username,
            password = current.password,
            confirmPassword = current.confirmPassword,
        )
        if (errors.hasError) {
            _uiState.update { it.copy(authErrors = errors, authError = null) }
            return
        }
        _uiState.update {
            it.copy(
                authSubmitting = true,
                authErrors = AuthFieldErrors(),
                authError = null,
            )
        }
        viewModelScope.launch {
            val result = withContext(Dispatchers.IO) {
                val machineId = identity.machineId()
                val username = current.username.trim()
                if (current.authMode == AuthMode.LOGIN) {
                    repository.signIn(username, current.password, machineId, current.rememberLogin)
                } else {
                    repository.register(username, current.password, machineId, current.rememberLogin)
                }
            }
            when (result) {
                is ApiResult.Success -> {
                    val token = result.value.token
                    sessionToken = token
                    _uiState.update {
                        it.copy(
                            gate = GateState.SignedIn,
                            authSubmitting = false,
                            password = "",
                            confirmPassword = "",
                            profile = null,
                            profileLoading = true,
                            profileError = null,
                            activeTab = MainTab.ME,
                        )
                    }
                    startSync(token)
                    loadAllData(token, initial = true, includeProfile = true)
                }
                is ApiResult.Failure -> {
                    val message = when (result.kind) {
                        ApiErrorKind.UNAUTHORIZED -> "用户名或密码错误，请检查后重试"
                        else -> result.message
                    }
                    _uiState.update { it.copy(authSubmitting = false, authError = message) }
                }
            }
        }
    }

    fun retryRestore() {
        if (_uiState.value.gate !is GateState.RestoreBlocked) return
        restoreSession()
    }

    fun clearRememberedSession() {
        stopSync()
        container.networkController.shutdownForSession()
        sessionToken = null
        bumpDataGenerations()
        repository.forgetRememberedSession()
        val current = _uiState.value
        _uiState.value = AppUiState(
            gate = GateState.SignedOut("已清除本地登录状态，请重新登录。"),
            username = current.username,
            rememberLogin = current.rememberLogin,
            themeMode = current.themeMode,
        )
    }

    fun signOut() {
        if (_uiState.value.logoutBusy) return
        stopSync()
        container.networkController.shutdownForSession()
        sessionToken = null
        bumpDataGenerations()
        val token = repository.detachSession()
        val current = _uiState.value
        _uiState.value = AppUiState(
            gate = GateState.SignedOut("已退出登录。"),
            username = current.username,
            rememberLogin = current.rememberLogin,
            themeMode = current.themeMode,
        )
        if (!token.isNullOrBlank()) {
            viewModelScope.launch(Dispatchers.IO) {
                repository.logoutRemote(token)
            }
        }
    }

    fun selectTab(tab: MainTab) {
        val current = _uiState.value
        if (tab == MainTab.ROOMS && current.activeTab == MainTab.ROOMS && current.selectedRoomId != null) {
            closeRoomDetail()
            return
        }
        val leavingRooms = tab != MainTab.ROOMS && current.selectedRoomId != null
        if (leavingRooms) {
            roomDetailGeneration += 1
            inviteUsesGeneration += 1
        }
        _uiState.update {
            it.copy(
                activeTab = tab,
                selectedRoomId = if (leavingRooms) null else it.selectedRoomId,
                roomDetail = if (leavingRooms) RoomDetailUiState() else it.roomDetail,
                revealedInvite = if (leavingRooms) null else it.revealedInvite,
                networkActionError = if (tab == MainTab.ROOMS) it.networkActionError else null,
            )
        }
        val token = sessionToken ?: return
        when (tab) {
            MainTab.ROOMS -> if (!_uiState.value.roomsLoaded) {
                loadRooms(token, showLoading = true, quiet = false)
            }
            MainTab.CONTACTS -> if (!_uiState.value.friendsLoaded) {
                loadFriends(token, showLoading = true, quiet = false)
            }
            MainTab.DEVICES -> if (!_uiState.value.devicesLoaded) {
                loadDevices(token, showLoading = true, quiet = false)
            }
            else -> Unit
        }
    }

    fun setThemeMode(mode: ThemeMode) {
        if (_uiState.value.themeMode == mode) return
        container.themeStore.save(mode)
        _uiState.update { it.copy(themeMode = mode) }
    }

    fun refreshProfile() {
        val token = sessionToken ?: return
        loadProfileAsync(token, showLoading = _uiState.value.profile == null)
    }

    fun onAppResumed() {
        if (_uiState.value.gate !is GateState.SignedIn) return
        val token = sessionToken ?: return
        val now = System.currentTimeMillis()
        if (now - lastResumeRefreshMs < RESUME_REFRESH_DEBOUNCE_MS) return
        lastResumeRefreshMs = now
        refreshAllData(token)
    }

    fun requestEnterRoom(roomId: String) {
        val room = _uiState.value.rooms.firstOrNull { it.networkId == roomId } ?: return
        if (!canConnectRoom(room)) {
            _uiState.update {
                it.copy(networkActionError = "仅已加入且非只读共享的房间可以进入组网。")
            }
            return
        }
        if (room.networkName.isBlank()) {
            _uiState.update {
                it.copy(networkActionError = "房间尚未取得有效组网配置，请刷新后重试。")
            }
            return
        }
        _uiState.update {
            it.copy(
                pendingVpnConsentRoomId = roomId,
                vpnConsentPromptSerial = it.vpnConsentPromptSerial + 1,
                networkActionError = null,
            )
        }
    }

    fun onVpnConsentResult(granted: Boolean) {
        val roomId = _uiState.value.pendingVpnConsentRoomId ?: return
        _uiState.update { it.copy(pendingVpnConsentRoomId = null) }
        if (!granted) {
            _uiState.update {
                it.copy(networkActionError = "未授予系统 VPN 权限，无法进入房间组网。")
            }
            return
        }
        val token = sessionToken ?: return
        val room = _uiState.value.rooms.firstOrNull { it.networkId == roomId } ?: return
        if (!canConnectRoom(room)) {
            _uiState.update {
                it.copy(networkActionError = "当前房间不可连接组网，请刷新后重试。")
            }
            return
        }
        container.networkController.connectAsync(
            token = token,
            username = _uiState.value.profile?.username ?: _uiState.value.username,
            rooms = _uiState.value.rooms,
            triggerRoomId = roomId,
        )
    }

    fun disconnectNetwork() {
        container.networkController.disconnectAsync(
            suppressFutureReconnect = true,
            message = "组网已断开",
        )
    }

    fun clearNetworkFeedback() {
        _uiState.update { it.copy(networkActionError = null) }
    }

    // -- Rooms -----------------------------------------------------------------

    fun refreshRooms() {
        val token = sessionToken ?: return
        loadRooms(token, showLoading = _uiState.value.rooms.isEmpty(), quiet = false)
        if (_uiState.value.selectedRoomId != null) {
            loadRoomDetail(token, _uiState.value.selectedRoomId.orEmpty(), initial = false)
        }
    }

    fun refreshSelectedRoom() {
        val token = sessionToken ?: return
        val roomId = _uiState.value.selectedRoomId ?: return
        loadRooms(token, showLoading = false, quiet = false)
        loadRoomDetail(token, roomId, initial = false)
    }

    fun selectRoom(roomId: String) {
        val room = _uiState.value.rooms.firstOrNull { it.networkId == roomId } ?: return
        if (isPendingShareRequest(room)) {
            _uiState.update {
                it.copy(roomActionError = "加入申请待房主确认，确认前不提供成员详情。")
            }
            return
        }
        roomDetailGeneration += 1
        inviteUsesGeneration += 1
        _uiState.update {
            it.copy(
                selectedRoomId = roomId,
                roomDetail = RoomDetailUiState(),
                revealedInvite = null,
                roomActionError = null,
                roomActionResult = null,
                networkActionError = null,
            )
        }
        sessionToken?.let { loadRoomDetail(it, roomId, initial = true) }
    }

    fun closeRoomDetail() {
        roomDetailGeneration += 1
        inviteUsesGeneration += 1
        _uiState.update {
            it.copy(
                selectedRoomId = null,
                roomDetail = RoomDetailUiState(),
                revealedInvite = null,
            )
        }
    }

    fun clearRoomFeedback() {
        _uiState.update { it.copy(roomActionError = null, roomActionResult = null) }
    }

    fun createRoom(displayName: String, serverGroupId: String) {
        val token = sessionToken ?: return
        if (!beginRoomAction("create-room")) return
        val name = displayName.trim()
        val groupId = serverGroupId.trim()
        val validation = validateRoomName(name)
        if (validation != null) {
            failRoomAction(token, validation)
            return
        }
        if (groupId.isEmpty()) {
            failRoomAction(token, "请选择一个可用的服务器组")
            return
        }
        viewModelScope.launch {
            if (!ensureDeviceRegisteredForAction(token)) return@launch
            val result = apiCall(token) {
                repository.createRoom(token, identity.machineId(), name, groupId)
            }
            when (result) {
                is ApiResult.Success -> {
                    val room = result.value
                    val message = if (room.joined) {
                        "房间已创建，当前设备已加入中心成员关系。进入房间后开始连接组网。"
                    } else {
                        "房间已创建，但当前设备尚未完成加入，请在房间详情中重试加入。"
                    }
                    succeedRoom(token, "create-room", message) { state ->
                        state.copy(
                            rooms = upsertRoom(state.rooms, room),
                            roomsLoaded = true,
                            roomsError = null,
                        )
                    }
                    if (sessionToken == token) {
                        syncNetworkRooms(token)
                        loadProfile(token, showLoading = false)
                        loadDevices(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failRoomAction(token, result.message)
            }
        }
    }

    fun redeemInvite(code: String) {
        val token = sessionToken ?: return
        if (!beginRoomAction("redeem-invite")) return
        val cleanCode = code.trim()
        validateInviteCode(cleanCode)?.let {
            failRoomAction(token, it)
            return
        }
        viewModelScope.launch {
            if (!ensureDeviceRegisteredForAction(token)) return@launch
            val result = apiCall(token) {
                repository.redeemInvite(token, cleanCode, identity.machineId())
            }
            when (result) {
                is ApiResult.Success -> {
                    val room = result.value
                    val message = if (isPendingShareRequest(room)) {
                        "加入申请已提交，等待房主确认。确认前不会分配配置，也不计入房间成员数。"
                    } else {
                        "邀请码已兑换，房间已加入。进入房间后开始连接组网。"
                    }
                    succeedRoom(token, "redeem-invite", message) { state ->
                        state.copy(
                            rooms = upsertRoom(state.rooms, room),
                            roomsLoaded = true,
                            roomsError = null,
                        )
                    }
                    if (sessionToken == token) {
                        syncNetworkRooms(token)
                        loadDevices(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failRoomAction(token, result.message)
            }
        }
    }

    fun joinRoom(roomId: String) {
        val token = sessionToken ?: return
        if (!beginRoomAction("join-room")) return
        viewModelScope.launch {
            if (!ensureDeviceRegisteredForAction(token)) return@launch
            val result = apiCall(token) {
                repository.joinRoom(token, roomId, identity.machineId())
            }
            when (result) {
                is ApiResult.Success -> {
                    val room = result.value
                    val message = if (room.joined) {
                        "已加入房间。进入房间后开始连接组网。"
                    } else {
                        "中心已返回房间信息，但当前设备仍未加入，请稍后重试。"
                    }
                    succeedRoom(token, "join-room", message) { state ->
                        state.copy(
                            rooms = upsertRoom(state.rooms, room),
                            roomsLoaded = true,
                            roomsError = null,
                        )
                    }
                    if (sessionToken == token) {
                        syncNetworkRooms(token)
                        if (_uiState.value.selectedRoomId == roomId) {
                            loadRoomDetail(token, roomId, initial = false)
                        }
                        loadDevices(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failRoomAction(token, result.message)
            }
        }
    }

    fun leaveRoom(roomId: String) {
        val token = sessionToken ?: return
        val prior = _uiState.value.rooms.firstOrNull { it.networkId == roomId }
        if (!beginRoomAction("leave-room")) return
        viewModelScope.launch {
            val result = apiCall(token) {
                repository.leaveRoom(token, roomId, identity.machineId())
            }
            when (result) {
                is ApiResult.Success -> {
                    val message = when {
                        prior == null -> "已提交退出请求。"
                        isPendingShareRequest(prior) -> "加入申请已撤回，邀请名额已退回。"
                        isReadOnlySharedRoom(prior) -> "只读共享已移除。"
                        prior.shared -> "已退出共享房间，共享关系已撤销。"
                        isRoomOwner(prior) -> "当前设备已退出房间，房间所有权与管理权限保持不变。"
                        else -> "已退出房间。"
                    }
                    val closingDetail = _uiState.value.selectedRoomId == roomId
                    if (closingDetail) {
                        roomDetailGeneration += 1
                        inviteUsesGeneration += 1
                    }
                    succeedRoom(token, "leave-room", message) { state ->
                        val nextRooms = if (prior?.shared == true) {
                            state.rooms.filterNot { it.networkId == roomId }
                        } else {
                            upsertRoom(state.rooms, result.value)
                        }
                        state.copy(
                            rooms = nextRooms,
                            roomsLoaded = true,
                            selectedRoomId = if (closingDetail) null else state.selectedRoomId,
                            roomDetail = if (closingDetail) RoomDetailUiState() else state.roomDetail,
                            revealedInvite = if (closingDetail) null else state.revealedInvite,
                        )
                    }
                    if (sessionToken == token) {
                        syncNetworkRooms(token)
                        loadRooms(token, showLoading = false, quiet = true)
                        loadDevices(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failRoomAction(token, result.message)
            }
        }
    }

    fun renameRoom(roomId: String, displayName: String) {
        val token = sessionToken ?: return
        if (!beginRoomAction("rename-room")) return
        val name = displayName.trim()
        validateRoomName(name)?.let {
            failRoomAction(token, it)
            return
        }
        viewModelScope.launch {
            val result = apiCall(token) {
                repository.renameRoom(token, roomId, identity.machineId(), name)
            }
            when (result) {
                is ApiResult.Success -> {
                    succeedRoom(token, "rename-room", "房间名称已更新。") { state ->
                        state.copy(
                            rooms = upsertRoom(state.rooms, result.value),
                            roomsLoaded = true,
                        )
                    }
                    if (sessionToken == token) {
                        syncNetworkRooms(token)
                    }
                }
                is ApiResult.Failure -> failRoomAction(token, result.message)
            }
        }
    }

    fun deleteRoom(roomId: String) {
        val token = sessionToken ?: return
        if (!beginRoomAction("delete-room")) return
        viewModelScope.launch {
            val result = apiCall(token) { repository.deleteRoom(token, roomId) }
            when (result) {
                is ApiResult.Success -> {
                    val closingDetail = _uiState.value.selectedRoomId == roomId
                    if (closingDetail) {
                        roomDetailGeneration += 1
                        inviteUsesGeneration += 1
                    }
                    succeedRoom(token, "delete-room", "房间已删除，相关联系人共享已撤销。") { state ->
                        state.copy(
                            rooms = state.rooms.filterNot { it.networkId == roomId },
                            selectedRoomId = if (closingDetail) null else state.selectedRoomId,
                            roomDetail = if (closingDetail) RoomDetailUiState() else state.roomDetail,
                            revealedInvite = if (closingDetail) null else state.revealedInvite,
                        )
                    }
                    if (sessionToken == token) {
                        syncNetworkRooms(token)
                        loadProfile(token, showLoading = false)
                        loadRooms(token, showLoading = false, quiet = true)
                        loadDevices(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failRoomAction(token, result.message)
            }
        }
    }

    fun rotateRoomSecret(roomId: String) {
        val token = sessionToken ?: return
        if (!beginRoomAction("rotate-secret")) return
        viewModelScope.launch {
            val result = apiCall(token) { repository.rotateRoomSecret(token, roomId) }
            when (result) {
                is ApiResult.Success -> {
                    val outcome = result.value
                    val parts = mutableListOf("房间网络密钥已轮换，密钥内容不会返回客户端。")
                    if (outcome.reconnectRequired) {
                        parts += "现有成员设备需要重新同步或重连后才会使用新密钥。"
                    }
                    if (outcome.shareErrors > 0) {
                        parts += "${outcome.shareErrors} 个共享同步失败，可稍后重试整屋同步。"
                    }
                    succeedRoom(token, "rotate-secret", parts.joinToString("")) { it }
                }
                is ApiResult.Failure -> failRoomAction(token, result.message)
            }
        }
    }

    fun resyncRoomShares(roomId: String) {
        val token = sessionToken ?: return
        if (!beginRoomAction("resync-shares")) return
        viewModelScope.launch {
            val result = apiCall(token) { repository.resyncRoomShares(token, roomId) }
            when (result) {
                is ApiResult.Success -> {
                    val outcome = result.value
                    val message = buildString {
                        append("已触发 ${outcome.synced} 台共享设备同步")
                        if (outcome.syncErrors > 0) {
                            append("，仍有 ${outcome.syncErrors} 台失败。")
                        } else {
                            append("，未发现同步失败。")
                        }
                    }
                    succeedRoom(token, "resync-shares", message) { it }
                    if (sessionToken == token) {
                        loadRoomDetail(token, roomId, initial = false)
                        loadRooms(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failRoomAction(token, result.message)
            }
        }
    }

    fun createInvite(
        roomId: String,
        expiresHours: Int,
        maxUses: Int,
        requiresApproval: Boolean,
    ) {
        val token = sessionToken ?: return
        if (!beginRoomAction("create-invite")) return
        if (expiresHours !in 1..168) {
            failRoomAction(token, "有效期需为 1–168 小时")
            return
        }
        if (maxUses !in 1..50) {
            failRoomAction(token, "可用次数需为 1–50")
            return
        }
        viewModelScope.launch {
            val result = apiCall(token) {
                repository.createInvite(token, roomId, expiresHours, maxUses, requiresApproval)
            }
            when (result) {
                is ApiResult.Success -> {
                    val created = result.value
                    val reveal = RevealedInvite(roomId, created.code)
                    succeedRoom(token, "create-invite", "邀请码已生成。明文仅显示本次，关闭后无法再次查看。") {
                        it.copy(revealedInvite = reveal)
                    }
                    if (sessionToken == token) {
                        loadRoomDetail(token, roomId, initial = false)
                    }
                }
                is ApiResult.Failure -> failRoomAction(token, result.message)
            }
        }
    }

    fun dismissRevealedInvite() {
        _uiState.update { it.copy(revealedInvite = null) }
    }

    fun revokeInvite(roomId: String, inviteId: String) {
        val token = sessionToken ?: return
        if (!beginRoomAction("revoke-invite")) return
        viewModelScope.launch {
            val result = apiCall(token) { repository.revokeInvite(token, roomId, inviteId) }
            when (result) {
                is ApiResult.Success -> {
                    succeedRoom(token, "revoke-invite", "邀请码已吊销，相关待确认申请已取消。") { it }
                    if (sessionToken == token) {
                        loadRoomDetail(token, roomId, initial = false)
                        loadRooms(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failRoomAction(token, result.message)
            }
        }
    }

    fun loadInviteUses(roomId: String, inviteId: String) {
        val token = sessionToken ?: return
        val generation = ++inviteUsesGeneration
        _uiState.update {
            it.copy(
                roomDetail = it.roomDetail.copy(
                    inviteUses = emptyList(),
                    inviteUsesInviteId = inviteId,
                    inviteUsesLoading = true,
                    inviteUsesError = null,
                ),
            )
        }
        viewModelScope.launch {
            val result = apiCall(token) { repository.inviteUses(token, roomId, inviteId) }
            if (sessionToken != token ||
                generation != inviteUsesGeneration ||
                _uiState.value.selectedRoomId != roomId
            ) {
                return@launch
            }
            when (result) {
                is ApiResult.Success -> _uiState.update {
                    it.copy(
                        roomDetail = it.roomDetail.copy(
                            inviteUses = result.value,
                            inviteUsesLoading = false,
                            inviteUsesError = null,
                        ),
                    )
                }
                is ApiResult.Failure -> _uiState.update {
                    it.copy(
                        roomDetail = it.roomDetail.copy(
                            inviteUsesLoading = false,
                            inviteUsesError = result.message,
                        ),
                    )
                }
            }
        }
    }

    fun clearInviteUses() {
        inviteUsesGeneration += 1
        _uiState.update {
            it.copy(
                roomDetail = it.roomDetail.copy(
                    inviteUses = emptyList(),
                    inviteUsesInviteId = null,
                    inviteUsesLoading = false,
                    inviteUsesError = null,
                ),
            )
        }
    }

    fun updateRoomMember(
        roomId: String,
        memberKey: String,
        virtualIpv4: String,
        note: String,
    ) {
        val token = sessionToken ?: return
        val current = _uiState.value
        val room = current.rooms.firstOrNull { it.networkId == roomId } ?: return
        val members = current.roomDetail.members
        val member = members?.members?.firstOrNull { it.key == memberKey } ?: return
        if (!canEditMember(room, member, members.canManage)) {
            _uiState.update { it.copy(roomActionError = "当前成员信息不可编辑。") }
            return
        }
        val ip = virtualIpv4.trim()
        val cleanNote = note.trim()
        val error = validateFixedIpv4(ip, room.virtualCidr) ?: validateMemberNote(cleanNote)
        if (error != null) {
            _uiState.update { it.copy(roomActionError = error, roomActionResult = null) }
            return
        }
        if (!beginRoomAction("update-member")) return
        viewModelScope.launch {
            val result = apiCall(token) {
                repository.updateRoomMember(token, roomId, memberKey, ip, cleanNote)
            }
            when (result) {
                is ApiResult.Success -> {
                    val message = if (result.value.syncErrors > 0) {
                        "成员信息已保存，但有 ${result.value.syncErrors} 台设备同步失败，可稍后重试整屋同步。"
                    } else {
                        "成员信息已保存。"
                    }
                    succeedRoom(token, "update-member", message) { it }
                    if (sessionToken == token) {
                        loadRoomDetail(token, roomId, initial = false)
                        loadRooms(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failRoomAction(token, result.message)
            }
        }
    }

    fun removeRoomMember(roomId: String, memberKey: String) {
        val token = sessionToken ?: return
        val room = _uiState.value.rooms.firstOrNull { it.networkId == roomId } ?: return
        val members = _uiState.value.roomDetail.members
        val member = members?.members?.firstOrNull { it.key == memberKey } ?: return
        if (!canRemoveRoomMember(room, member, members.canManage)) {
            _uiState.update { it.copy(roomActionError = "当前设备或该成员不能被移出房间。") }
            return
        }
        if (!beginRoomAction("remove-member")) return
        viewModelScope.launch {
            if (member.friendUserId != null) {
                val result = apiCall(token) {
                    repository.unshareRoom(token, roomId, member.friendUserId)
                }
                when (result) {
                    is ApiResult.Success -> {
                        val message = if (member.kind == "invite") {
                            "已移出邀请成员，并回收其共享配置与成员备注。"
                        } else {
                            "已撤销该联系人的房间共享，并回收共享成员备注。"
                        }
                        succeedRoom(token, "remove-member", message) { state ->
                            state.copy(friends = result.value, friendsLoaded = true)
                        }
                        if (sessionToken == token) {
                            loadRoomDetail(token, roomId, initial = false)
                            loadRooms(token, showLoading = false, quiet = true)
                            loadDevices(token, showLoading = false, quiet = true)
                        }
                    }
                    is ApiResult.Failure -> failRoomAction(token, result.message)
                }
            } else {
                val result = apiCall(token) {
                    repository.removeRoomMember(token, roomId, memberKey)
                }
                when (result) {
                    is ApiResult.Success -> {
                        succeedRoom(
                            token,
                            "remove-member",
                            "已将该设备移出房间，固定虚拟 IP 与备注已回收。",
                        ) { it }
                        if (sessionToken == token) {
                            loadRoomDetail(token, roomId, initial = false)
                            loadRooms(token, showLoading = false, quiet = true)
                            loadDevices(token, showLoading = false, quiet = true)
                        }
                    }
                    is ApiResult.Failure -> failRoomAction(token, result.message)
                }
            }
        }
    }

    fun approveRoomShare(roomId: String, shareId: String) {
        val token = sessionToken ?: return
        if (!beginRoomAction("approve-share")) return
        viewModelScope.launch {
            val result = apiCall(token) { repository.approveRoomShare(token, roomId, shareId) }
            when (result) {
                is ApiResult.Success -> {
                    val message = if (result.value.syncErrors > 0) {
                        "已通过加入申请，但有 ${result.value.syncErrors} 台设备同步失败，可稍后重试整屋同步。"
                    } else {
                        "已通过加入申请，中心已开始下发成员配置。"
                    }
                    succeedRoom(token, "approve-share", message) { it }
                    if (sessionToken == token) {
                        loadRoomDetail(token, roomId, initial = false)
                        loadRooms(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failRoomAction(token, result.message)
            }
        }
    }

    fun rejectRoomShare(roomId: String, shareId: String) {
        val token = sessionToken ?: return
        if (!beginRoomAction("reject-share")) return
        viewModelScope.launch {
            val result = apiCall(token) { repository.rejectRoomShare(token, roomId, shareId) }
            when (result) {
                is ApiResult.Success -> {
                    succeedRoom(token, "reject-share", "已拒绝加入申请，邀请名额已退回。") { it }
                    if (sessionToken == token) {
                        loadRoomDetail(token, roomId, initial = false)
                        loadRooms(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failRoomAction(token, result.message)
            }
        }
    }

    fun unshareRoomFromDetail(roomId: String, friendUserId: Long) {
        val token = sessionToken ?: return
        if (!beginRoomAction("unshare-room")) return
        viewModelScope.launch {
            val result = apiCall(token) {
                repository.unshareRoom(token, roomId, friendUserId)
            }
            when (result) {
                is ApiResult.Success -> {
                    succeedRoom(token, "unshare-room", "已撤销该联系人的房间共享。") { state ->
                        state.copy(friends = result.value, friendsLoaded = true)
                    }
                    if (sessionToken == token) {
                        loadRoomDetail(token, roomId, initial = false)
                        loadRooms(token, showLoading = false, quiet = true)
                        loadDevices(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failRoomAction(token, result.message)
            }
        }
    }

    // -- Friends ---------------------------------------------------------------

    fun refreshFriends() {
        val token = sessionToken ?: return
        loadFriends(token, showLoading = _uiState.value.friends == null, quiet = false)
        loadRooms(token, showLoading = false, quiet = true)
    }

    fun clearFriendsFeedback() {
        _uiState.update { it.copy(friendsActionError = null, friendsActionResult = null) }
    }

    fun sendFriendRequest(username: String, message: String) {
        val token = sessionToken ?: return
        if (!beginFriendsAction("add-friend")) return
        val cleanUsername = username.trim()
        val cleanMessage = message.trim()
        val error = validateFriendUsername(cleanUsername) ?: validateFriendMessage(cleanMessage)
        if (error != null) {
            failFriendsAction(token, error)
            return
        }
        viewModelScope.launch {
            val result = apiCall(token) {
                repository.sendFriendRequest(
                    token,
                    cleanUsername,
                    cleanMessage.takeIf { it.isNotEmpty() },
                )
            }
            when (result) {
                is ApiResult.Success -> succeedFriends(
                    token,
                    "add-friend",
                    "好友申请已发送，等待对方处理。",
                ) { state ->
                    state.copy(friends = result.value, friendsLoaded = true, friendsError = null)
                }
                is ApiResult.Failure -> failFriendsAction(token, result.message)
            }
        }
    }

    fun respondFriendRequest(requestId: Long, accept: Boolean) {
        val token = sessionToken ?: return
        if (!beginFriendsAction("respond-friend")) return
        viewModelScope.launch {
            val result = apiCall(token) {
                repository.respondFriendRequest(token, requestId, accept)
            }
            when (result) {
                is ApiResult.Success -> succeedFriends(
                    token,
                    "respond-friend",
                    if (accept) "已接受好友申请。" else "已拒绝好友申请。",
                ) { state ->
                    state.copy(friends = result.value, friendsLoaded = true, friendsError = null)
                }
                is ApiResult.Failure -> failFriendsAction(token, result.message)
            }
        }
    }

    fun removeFriend(friendUserId: Long) {
        val token = sessionToken ?: return
        if (!beginFriendsAction("remove-friend")) return
        viewModelScope.launch {
            val result = apiCall(token) { repository.removeFriend(token, friendUserId) }
            when (result) {
                is ApiResult.Success -> {
                    succeedFriends(
                        token,
                        "remove-friend",
                        "已移除联系人，相关房间共享已撤销。",
                    ) { state ->
                        state.copy(friends = result.value, friendsLoaded = true, friendsError = null)
                    }
                    if (sessionToken == token) {
                        loadRooms(token, showLoading = false, quiet = true)
                        refreshSelectedRoomIfNeeded(token)
                        loadDevices(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failFriendsAction(token, result.message)
            }
        }
    }

    fun shareRoom(roomId: String, friendUserId: Long, access: String) {
        val token = sessionToken ?: return
        if (access != "connect" && access != "view") {
            _uiState.update { it.copy(friendsActionError = "共享权限只能是只读或可加入。") }
            return
        }
        if (!beginFriendsAction("share-room")) return
        viewModelScope.launch {
            val result = apiCall(token) {
                repository.shareRoom(token, roomId, friendUserId, access)
            }
            when (result) {
                is ApiResult.Success -> {
                    val accessLabel = if (access == "view") "只读查看" else "可加入组网"
                    succeedFriends(
                        token,
                        "share-room",
                        "房间已共享，权限为$accessLabel。",
                    ) { state ->
                        state.copy(friends = result.value, friendsLoaded = true, friendsError = null)
                    }
                    if (sessionToken == token) {
                        loadRooms(token, showLoading = false, quiet = true)
                        refreshSelectedRoomIfNeeded(token)
                        loadDevices(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failFriendsAction(token, result.message)
            }
        }
    }

    fun unshareRoom(roomId: String, friendUserId: Long) {
        val token = sessionToken ?: return
        if (!beginFriendsAction("unshare-room")) return
        viewModelScope.launch {
            val result = apiCall(token) {
                repository.unshareRoom(token, roomId, friendUserId)
            }
            when (result) {
                is ApiResult.Success -> {
                    succeedFriends(token, "unshare-room", "已撤销该房间共享。") { state ->
                        state.copy(friends = result.value, friendsLoaded = true, friendsError = null)
                    }
                    if (sessionToken == token) {
                        loadRooms(token, showLoading = false, quiet = true)
                        refreshSelectedRoomIfNeeded(token)
                        loadDevices(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failFriendsAction(token, result.message)
            }
        }
    }

    // -- Devices ---------------------------------------------------------------

    fun refreshDevices() {
        val token = sessionToken ?: return
        loadDevices(token, showLoading = _uiState.value.devices.isEmpty(), quiet = false)
    }

    fun clearDeviceFeedback() {
        _uiState.update { it.copy(deviceActionError = null, deviceActionResult = null) }
    }

    fun renameDevice(machineId: String, alias: String) {
        val token = sessionToken ?: return
        if (machineId.isBlank()) return
        if (!beginDeviceAction("rename-device")) return
        val cleanAlias = alias.trim()
        validateDeviceAlias(cleanAlias)?.let {
            failDeviceAction(token, it)
            return
        }
        viewModelScope.launch {
            val result = apiCall(token) { repository.renameDevice(token, machineId, cleanAlias) }
            when (result) {
                is ApiResult.Success -> {
                    succeedDevice(
                        token,
                        "rename-device",
                        if (cleanAlias.isEmpty()) "已恢复默认设备名称。" else "设备名称已更新。",
                    ) { it }
                    if (sessionToken == token) {
                        loadDevices(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failDeviceAction(token, result.message)
            }
        }
    }

    fun removeDevice(machineId: String, block: Boolean) {
        val token = sessionToken ?: return
        val device = _uiState.value.devices.firstOrNull { it.machineId == machineId } ?: return
        if (!canRemoveOrBlockDevice(device)) {
            _uiState.update { it.copy(deviceActionError = "当前设备不能移除或封禁。") }
            return
        }
        val action = if (block) "block-device" else "remove-device"
        if (!beginDeviceAction(action)) return
        viewModelScope.launch {
            val result = apiCall(token) {
                repository.removeDevice(
                    token = token,
                    machineId = machineId,
                    block = block,
                    currentMachineId = identity.machineId(),
                )
            }
            when (result) {
                is ApiResult.Success -> {
                    succeedDevice(
                        token,
                        action,
                        if (block) {
                            "设备已封禁，并移出已登记设备列表。可在本页解除封禁。"
                        } else {
                            "设备已移除。若设备仍可访问中心，之后可能重新登记。"
                        },
                    ) { it }
                    if (sessionToken == token) {
                        loadDevices(token, showLoading = false, quiet = true)
                        loadRooms(token, showLoading = false, quiet = true)
                        loadFriends(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failDeviceAction(token, result.message)
            }
        }
    }

    fun unblockDevice(machineId: String) {
        val token = sessionToken ?: return
        if (machineId.isBlank()) return
        if (!beginDeviceAction("unblock-device")) return
        viewModelScope.launch {
            val result = apiCall(token) { repository.unblockDevice(token, machineId) }
            when (result) {
                is ApiResult.Success -> {
                    succeedDevice(
                        token,
                        "unblock-device",
                        "已解除设备封禁，设备下次连接中心时会重新登记。",
                    ) { it }
                    if (sessionToken == token) {
                        loadDevices(token, showLoading = false, quiet = true)
                    }
                }
                is ApiResult.Failure -> failDeviceAction(token, result.message)
            }
        }
    }

    // -- Loading and synchronization -------------------------------------------

    private fun restoreSession() {
        _uiState.update { it.copy(gate = GateState.Restoring) }
        viewModelScope.launch {
            when (val outcome = withContext(Dispatchers.IO) { repository.restore() }) {
                is RestoreOutcome.Verified -> {
                    sessionToken = outcome.token
                    _uiState.update {
                        it.copy(
                            gate = GateState.SignedIn,
                            profile = outcome.profile,
                            profileLoading = false,
                            profileError = null,
                            activeTab = MainTab.HOME,
                            authSubmitting = false,
                        )
                    }
                    startSync(outcome.token)
                    loadAllData(outcome.token, initial = true, includeProfile = false)
                }
                is RestoreOutcome.SignedOut -> {
                    sessionToken = null
                    _uiState.update {
                        it.copy(
                            gate = GateState.SignedOut(outcome.message),
                            profile = null,
                            profileLoading = false,
                            authSubmitting = false,
                        )
                    }
                }
                is RestoreOutcome.Unverified -> {
                    _uiState.update {
                        it.copy(
                            gate = GateState.RestoreBlocked(outcome.message),
                            authSubmitting = false,
                        )
                    }
                }
            }
        }
    }

    private suspend fun loadProfile(token: String, showLoading: Boolean) {
        profileMutex.withLock {
            if (sessionToken != token) return
            if (showLoading) {
                _uiState.update { it.copy(profileLoading = true, profileError = null) }
            }
            val result = apiCall(token) { repository.loadProfile(token) }
            if (sessionToken != token) return
            when (result) {
                is ApiResult.Success -> _uiState.update {
                    it.copy(
                        profile = result.value,
                        profileLoading = false,
                        profileError = null,
                    )
                }
                is ApiResult.Failure -> {
                    if (result.kind == ApiErrorKind.UNAUTHORIZED || result.kind == ApiErrorKind.FORBIDDEN) {
                        val invalidated = withContext(Dispatchers.IO) {
                            repository.invalidateIfCurrent(token)
                        }
                        if (invalidated && sessionToken == token) {
                            forceSignOut("登录会话已失效，请重新登录。")
                        }
                    } else {
                        _uiState.update {
                            it.copy(
                                profileLoading = false,
                                profileError = result.message,
                            )
                        }
                    }
                }
            }
        }
    }

    private fun loadAllData(token: String, initial: Boolean, includeProfile: Boolean) {
        if (includeProfile) {
            loadProfileAsync(token, showLoading = initial)
        }
        loadRooms(token, showLoading = initial, quiet = !initial)
        loadFriends(token, showLoading = initial, quiet = !initial)
        loadDevices(token, showLoading = initial, quiet = !initial)
        _uiState.value.selectedRoomId?.let {
            loadRoomDetail(token, it, initial = initial)
        }
    }

    private fun loadProfileAsync(token: String, showLoading: Boolean) {
        viewModelScope.launch { loadProfile(token, showLoading) }
    }

    private fun refreshAllData(token: String) {
        if (sessionToken != token) return
        loadAllData(token, initial = false, includeProfile = true)
    }

    private fun loadRooms(token: String, showLoading: Boolean, quiet: Boolean) {
        if (sessionToken != token) return
        val generation = ++roomsGeneration
        if (showLoading) {
            _uiState.update { it.copy(roomsLoading = true, roomsError = null) }
        }
        viewModelScope.launch {
            val result = apiCall(token) { repository.rooms(token, identity.machineId()) }
            if (sessionToken != token || generation != roomsGeneration) return@launch
            when (result) {
                is ApiResult.Success -> {
                    val selected = _uiState.value.selectedRoomId
                    val lost = selected != null && result.value.none { it.networkId == selected }
                    _uiState.update { state ->
                        state.copy(
                            rooms = result.value,
                            roomsLoaded = true,
                            roomsLoading = false,
                            roomsError = null,
                            selectedRoomId = if (lost) null else state.selectedRoomId,
                            roomDetail = if (lost) RoomDetailUiState() else state.roomDetail,
                            revealedInvite = if (lost) null else state.revealedInvite,
                            roomActionError = if (lost) "当前房间已不可用或已被删除。" else state.roomActionError,
                        )
                    }
                    if (lost) roomDetailGeneration += 1
                    syncNetworkRooms(token)
                }
                is ApiResult.Failure -> _uiState.update { state ->
                    state.copy(
                        roomsLoading = false,
                        roomsError = if (!quiet || state.rooms.isEmpty()) result.message else state.roomsError,
                    )
                }
            }
        }
    }

    private fun loadFriends(token: String, showLoading: Boolean, quiet: Boolean) {
        if (sessionToken != token) return
        val generation = ++friendsGeneration
        if (showLoading) {
            _uiState.update { it.copy(friendsLoading = true, friendsError = null) }
        }
        viewModelScope.launch {
            val result = apiCall(token) { repository.friends(token, identity.machineId()) }
            if (sessionToken != token || generation != friendsGeneration) return@launch
            when (result) {
                is ApiResult.Success -> _uiState.update {
                    it.copy(
                        friends = result.value,
                        friendsLoaded = true,
                        friendsLoading = false,
                        friendsError = null,
                    )
                }
                is ApiResult.Failure -> _uiState.update { state ->
                    state.copy(
                        friendsLoading = false,
                        friendsError = if (!quiet || state.friends == null) result.message else state.friendsError,
                    )
                }
            }
        }
    }

    private fun loadDevices(token: String, showLoading: Boolean, quiet: Boolean) {
        if (sessionToken != token) return
        val generation = ++devicesGeneration
        if (showLoading) {
            _uiState.update { it.copy(devicesLoading = true, devicesError = null) }
        }
        viewModelScope.launch {
            val result = apiCall(token) { fetchDeviceSnapshot(token) }
            if (sessionToken != token || generation != devicesGeneration) return@launch
            when (result) {
                is ApiResult.Success -> _uiState.update {
                    it.copy(
                        devices = result.value.devices,
                        blockedDevices = result.value.blocked,
                        devicesLoaded = true,
                        devicesLoading = false,
                        devicesError = null,
                    )
                }
                is ApiResult.Failure -> _uiState.update { state ->
                    state.copy(
                        devicesLoading = false,
                        devicesError = if (!quiet || !state.devicesLoaded) result.message else state.devicesError,
                    )
                }
            }
        }
    }

    private suspend fun fetchDeviceSnapshot(token: String): ApiResult<DeviceSnapshot> =
        when (val devices = repository.devices(token, identity.machineId())) {
            is ApiResult.Failure -> devices
            is ApiResult.Success -> when (val blocked = repository.blockedDevices(token)) {
                is ApiResult.Failure -> blocked
                is ApiResult.Success -> ApiResult.Success(DeviceSnapshot(devices.value, blocked.value))
            }
        }

    private fun loadRoomDetail(token: String, roomId: String, initial: Boolean) {
        if (sessionToken != token || _uiState.value.selectedRoomId != roomId) return
        val room = _uiState.value.rooms.firstOrNull { it.networkId == roomId } ?: return
        val generation = ++roomDetailGeneration
        inviteUsesGeneration += 1
        if (isPendingShareRequest(room) || isReadOnlySharedRoom(room)) {
            _uiState.update {
                it.copy(
                    roomDetail = RoomDetailUiState(),
                    revealedInvite = null,
                )
            }
            return
        }
        val owner = isRoomOwner(room) && !room.shared
        val previous = _uiState.value.roomDetail
        val membersFirstLoad = initial || previous.members == null
        val invitesFirstLoad = owner && (initial || previous.invites.isEmpty())
        _uiState.update { state ->
            state.copy(
                roomDetail = state.roomDetail.copy(
                    members = if (initial) null else state.roomDetail.members,
                    membersLoading = membersFirstLoad,
                    membersError = null,
                    invites = if (initial) emptyList() else state.roomDetail.invites,
                    invitesLoading = invitesFirstLoad,
                    invitesError = null,
                    inviteUses = if (initial) emptyList() else state.roomDetail.inviteUses,
                    inviteUsesInviteId = if (initial) null else state.roomDetail.inviteUsesInviteId,
                    inviteUsesLoading = false,
                    inviteUsesError = null,
                ),
            )
        }
        viewModelScope.launch {
            val membersResult = apiCall(token) {
                repository.roomMembers(token, roomId, identity.machineId())
            }
            if (sessionToken != token ||
                generation != roomDetailGeneration ||
                _uiState.value.selectedRoomId != roomId
            ) {
                return@launch
            }
            when (membersResult) {
                is ApiResult.Success -> _uiState.update {
                    it.copy(
                        roomDetail = it.roomDetail.copy(
                            members = membersResult.value,
                            membersLoading = false,
                            membersError = null,
                        ),
                    )
                }
                is ApiResult.Failure -> _uiState.update {
                    it.copy(
                        roomDetail = it.roomDetail.copy(
                            membersLoading = false,
                            membersError = membersResult.message,
                        ),
                    )
                }
            }
            if (!owner) {
                _uiState.update {
                    it.copy(
                        roomDetail = it.roomDetail.copy(
                            invites = emptyList(),
                            invitesLoading = false,
                            invitesError = null,
                        ),
                    )
                }
                return@launch
            }
            val invitesResult = apiCall(token) { repository.listInvites(token, roomId) }
            if (sessionToken != token ||
                generation != roomDetailGeneration ||
                _uiState.value.selectedRoomId != roomId
            ) {
                return@launch
            }
            when (invitesResult) {
                is ApiResult.Success -> _uiState.update {
                    it.copy(
                        roomDetail = it.roomDetail.copy(
                            invites = invitesResult.value,
                            invitesLoading = false,
                            invitesError = null,
                        ),
                    )
                }
                is ApiResult.Failure -> _uiState.update {
                    it.copy(
                        roomDetail = it.roomDetail.copy(
                            invitesLoading = false,
                            invitesError = invitesResult.message,
                        ),
                    )
                }
            }
        }
    }

    private fun refreshSelectedRoomIfNeeded(token: String) {
        val selected = _uiState.value.selectedRoomId ?: return
        loadRoomDetail(token, selected, initial = false)
    }

    private fun startSync(token: String) {
        stopSync()
        connectedOnce = false
        syncJob = viewModelScope.launch {
            val unauthorized = AtomicBoolean(false)
            eventStream.run(
                token = token,
                onState = { streamState ->
                    if (streamState == EventStreamState.UNAUTHORIZED) unauthorized.set(true)
                    viewModelScope.launch { handleStreamState(token, streamState) }
                },
                onEvent = { event ->
                    viewModelScope.launch {
                        if (sessionToken == token) handleServerEvent(token, event.name)
                    }
                },
            )
            if (sessionToken == token && !unauthorized.get()) {
                refreshAllData(token)
            }
        }
    }

    private fun handleStreamState(token: String, state: EventStreamState) {
        if (sessionToken != token) return
        when (state) {
            EventStreamState.CONNECTING -> _uiState.update { it.copy(syncStatus = SyncStatus.CONNECTING) }
            EventStreamState.CONNECTED -> {
                stopPolling()
                val reconnected = connectedOnce
                connectedOnce = true
                _uiState.update { it.copy(syncStatus = SyncStatus.CONNECTED) }
                if (reconnected) refreshAllData(token)
            }
            EventStreamState.RECONNECTING -> _uiState.update { it.copy(syncStatus = SyncStatus.RECONNECTING) }
            EventStreamState.UNSUPPORTED -> {
                _uiState.update { it.copy(syncStatus = SyncStatus.POLLING) }
                startPolling(token)
            }
            EventStreamState.UNAUTHORIZED -> invalidateSession(token)
        }
    }

    private fun handleServerEvent(token: String, name: String) {
        when (name) {
            "session" -> {
                loadProfileAsync(token, showLoading = false)
                loadRooms(token, showLoading = false, quiet = true)
                loadFriends(token, showLoading = false, quiet = true)
            }
            "rooms" -> {
                loadRooms(token, showLoading = false, quiet = true)
                loadProfileAsync(token, showLoading = false)
                refreshSelectedRoomIfNeeded(token)
                loadDevices(token, showLoading = false, quiet = true)
            }
            "friends" -> {
                loadFriends(token, showLoading = false, quiet = true)
                loadRooms(token, showLoading = false, quiet = true)
            }
            "notifications" -> {
                loadRooms(token, showLoading = false, quiet = true)
                loadFriends(token, showLoading = false, quiet = true)
            }
            "resync" -> refreshAllData(token)
        }
    }

    private fun invalidateSession(token: String) {
        viewModelScope.launch {
            val invalidated = withContext(Dispatchers.IO) { repository.invalidateIfCurrent(token) }
            if (invalidated && sessionToken == token) {
                forceSignOut("登录会话已失效，请重新登录。")
            }
        }
    }

    private fun startPolling(token: String) {
        if (pollingJob?.isActive == true) return
        pollingJob = viewModelScope.launch {
            while (isActive && sessionToken == token) {
                delay(DATA_POLL_INTERVAL_MS)
                if (sessionToken != token) break
                refreshAllData(token)
            }
        }
    }

    private fun stopPolling() {
        pollingJob?.cancel()
        pollingJob = null
    }

    private fun stopSync() {
        stopPolling()
        syncJob?.cancel()
        syncJob = null
        _uiState.update { it.copy(syncStatus = SyncStatus.OFF) }
    }

    private fun forceSignOut(message: String) {
        stopSync()
        container.networkController.shutdownForSession()
        sessionToken = null
        bumpDataGenerations()
        val current = _uiState.value
        _uiState.value = AppUiState(
            gate = GateState.SignedOut(message),
            username = current.username,
            rememberLogin = current.rememberLogin,
            themeMode = current.themeMode,
        )
    }

    private fun bumpDataGenerations() {
        roomsGeneration += 1
        friendsGeneration += 1
        devicesGeneration += 1
        roomDetailGeneration += 1
        inviteUsesGeneration += 1
    }

    // -- Action helpers --------------------------------------------------------

    private fun beginRoomAction(action: String): Boolean {
        if (_uiState.value.roomBusyAction != null) return false
        _uiState.update {
            it.copy(
                roomBusyAction = action,
                roomActionError = null,
                roomActionResult = null,
            )
        }
        return true
    }

    private suspend fun ensureDeviceRegisteredForAction(token: String): Boolean {
        if (sessionToken != token) return false
        return when (
            val outcome = container.networkController.ensureDeviceRegistered(
                token = token,
                machineId = identity.machineId(),
            )
        ) {
            RegistrationOutcome.Registered -> true
            is RegistrationOutcome.Failed -> {
                failRoomAction(token, outcome.message)
                false
            }
        }
    }

    private fun syncNetworkRooms(token: String) {
        if (sessionToken != token) return
        container.networkController.syncRoomsAsync(token, _uiState.value.rooms)
    }

    private fun succeedRoom(
        token: String,
        action: String,
        message: String,
        mutate: (AppUiState) -> AppUiState,
    ) {
        if (sessionToken != token) return
        val feedback = nextFeedback(action, message)
        _uiState.update { state ->
            mutate(state).copy(
                roomBusyAction = null,
                roomActionError = null,
                roomActionResult = feedback,
            )
        }
    }

    private fun failRoomAction(token: String, message: String) {
        if (sessionToken != token) return
        _uiState.update {
            it.copy(
                roomBusyAction = null,
                roomActionError = message,
                roomActionResult = null,
            )
        }
    }

    private fun beginFriendsAction(action: String): Boolean {
        if (_uiState.value.friendsBusyAction != null) return false
        _uiState.update {
            it.copy(
                friendsBusyAction = action,
                friendsActionError = null,
                friendsActionResult = null,
            )
        }
        return true
    }

    private fun succeedFriends(
        token: String,
        action: String,
        message: String,
        mutate: (AppUiState) -> AppUiState,
    ) {
        if (sessionToken != token) return
        val feedback = nextFeedback(action, message)
        _uiState.update { state ->
            mutate(state).copy(
                friendsBusyAction = null,
                friendsActionError = null,
                friendsActionResult = feedback,
            )
        }
    }

    private fun failFriendsAction(token: String, message: String) {
        if (sessionToken != token) return
        _uiState.update {
            it.copy(
                friendsBusyAction = null,
                friendsActionError = message,
                friendsActionResult = null,
            )
        }
    }

    private fun beginDeviceAction(action: String): Boolean {
        if (_uiState.value.deviceBusyAction != null) return false
        _uiState.update {
            it.copy(
                deviceBusyAction = action,
                deviceActionError = null,
                deviceActionResult = null,
            )
        }
        return true
    }

    private fun succeedDevice(
        token: String,
        action: String,
        message: String,
        mutate: (AppUiState) -> AppUiState,
    ) {
        if (sessionToken != token) return
        val feedback = nextFeedback(action, message)
        _uiState.update { state ->
            mutate(state).copy(
                deviceBusyAction = null,
                deviceActionError = null,
                deviceActionResult = feedback,
            )
        }
    }

    private fun failDeviceAction(token: String, message: String) {
        if (sessionToken != token) return
        _uiState.update {
            it.copy(
                deviceBusyAction = null,
                deviceActionError = message,
                deviceActionResult = null,
            )
        }
    }

    private fun nextFeedback(action: String, message: String): ActionFeedback {
        feedbackSerial += 1
        return ActionFeedback(action = action, serial = feedbackSerial, message = message)
    }

    private fun upsertRoom(rooms: List<RoomInfo>, room: RoomInfo): List<RoomInfo> {
        val index = rooms.indexOfFirst { it.networkId == room.networkId }
        if (index < 0) return listOf(room) + rooms
        return rooms.toMutableList().also { it[index] = room }
    }

    private suspend fun <T> apiCall(
        token: String,
        call: suspend () -> ApiResult<T>,
    ): ApiResult<T> {
        val result = withContext(Dispatchers.IO) { call() }
        if (result is ApiResult.Failure &&
            result.kind == ApiErrorKind.UNAUTHORIZED &&
            sessionToken == token
        ) {
            val invalidated = withContext(Dispatchers.IO) { repository.invalidateIfCurrent(token) }
            if (invalidated && sessionToken == token) {
                forceSignOut("登录会话已失效，请重新登录。")
            }
        }
        return result
    }

    private companion object {
        const val RESUME_REFRESH_DEBOUNCE_MS = 15_000L
        const val DATA_POLL_INTERVAL_MS = 20_000L
    }
}
