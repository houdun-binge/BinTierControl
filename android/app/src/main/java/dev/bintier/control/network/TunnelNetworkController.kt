package dev.bintier.control.network

import dev.bintier.control.data.ApiErrorKind
import dev.bintier.control.data.ApiResult
import dev.bintier.control.data.CenterInfo
import dev.bintier.control.data.DeviceIdentityStore
import dev.bintier.control.data.RoomInfo
import dev.bintier.control.domain.canConnectRoom
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.util.concurrent.atomic.AtomicLong

class TunnelNetworkController(
    private val scope: CoroutineScope,
    private val gateway: NetworkCenterGateway,
    private val bridge: EasyTierBridge,
    private val vpnGateway: VpnGateway,
    private val identity: DeviceIdentityStore,
    private val pollIntervalMs: Long = 350L,
    private val readinessTimeoutMs: Long = 20_000L,
    private val monitorIntervalMs: Long = 2_500L,
    private val registrationPollMs: Long = 500L,
    private val registrationTimeoutMs: Long = 25_000L,
    private val networkChangeDebounceMs: Long = 500L,
) {
    private val _state = MutableStateFlow(TunnelUiState())
    val state: StateFlow<TunnelUiState> = _state.asStateFlow()

    private val _sessionExpired = MutableSharedFlow<String>(extraBufferCapacity = 8)
    val sessionExpired: SharedFlow<String> = _sessionExpired.asSharedFlow()

    private val operationMutex = Mutex()
    private val generation = AtomicLong(0)
    private val networkChangeGeneration = AtomicLong(0)
    private var sessionJob: Job? = null
    private var monitorJob: Job? = null

    @Volatile
    private var desired: DesiredNetworkSession? = null

    @Volatile
    private var suppressed = true

    @Volatile
    private var appliedConfigGenerations: Map<String, String> = emptyMap()

    fun connectAsync(
        token: String,
        username: String,
        rooms: List<RoomInfo>,
        triggerRoomId: String,
    ) {
        if (token.isBlank()) return
        val snapshots = connectableSnapshots(rooms)
        val triggerRoom = rooms.firstOrNull { it.networkId == triggerRoomId } ?: return
        if (!canConnectRoom(triggerRoom) || triggerRoom.networkName.isBlank()) return
        val trigger = snapshots.firstOrNull { it.id == triggerRoomId } ?: return
        val session = DesiredNetworkSession(
            token = token,
            username = username,
            triggerRoomId = triggerRoomId,
            triggerRoomName = trigger.displayName,
            rooms = snapshots,
        )
        beginConnect(session)
    }

    fun disconnectAsync(
        suppressFutureReconnect: Boolean = true,
        message: String? = "组网已断开",
        asError: Boolean = false,
    ) {
        val nextGeneration = generation.incrementAndGet()
        if (suppressFutureReconnect) suppressed = true
        desired = null
        appliedConfigGenerations = emptyMap()
        cancelSessionJobs()
        _state.update {
            it.copy(
                phase = TunnelPhase.DISCONNECTING,
                connectedRoomIds = emptySet(),
                message = message ?: "正在断开组网",
            )
        }
        scope.launch {
            operationMutex.withLock { cleanupNativeLocked(closeVpn = true) }
            if (generation.get() == nextGeneration) {
                _state.value = TunnelUiState(
                    phase = if (asError) TunnelPhase.ERROR else TunnelPhase.IDLE,
                    message = message,
                )
            }
        }
    }

    fun shutdownForSession() {
        disconnectAsync(
            suppressFutureReconnect = true,
            message = null,
            asError = false,
        )
    }

    fun onVpnRevoked() {
        disconnectAsync(
            suppressFutureReconnect = true,
            message = "系统已撤销 VPN 权限，组网已断开。",
            asError = true,
        )
    }

    fun onNetworkChanged() {
        if (desired == null || suppressed) return
        val changeGeneration = networkChangeGeneration.incrementAndGet()
        scope.launch {
            delay(networkChangeDebounceMs)
            if (networkChangeGeneration.get() != changeGeneration || desired == null || suppressed) {
                return@launch
            }
            reconnectActive()
        }
    }

    fun syncRoomsAsync(token: String, rooms: List<RoomInfo>) {
        val current = desired ?: return
        if (current.token != token || suppressed) return
        val snapshots = connectableSnapshots(rooms)
        val trigger = snapshots.firstOrNull { it.id == current.triggerRoomId }
        if (trigger == null) {
            disconnectAsync(
                suppressFutureReconnect = true,
                message = "当前组网房间已退出或不可用，组网已断开。",
                asError = false,
            )
            return
        }
        val membershipUnchanged =
            current.rooms.map { it.id to it.networkName } ==
                snapshots.map { it.id to it.networkName }
        if (!membershipUnchanged) {
            beginConnect(
                current.copy(
                    triggerRoomName = trigger.displayName,
                    rooms = snapshots,
                ),
            )
            return
        }
        val updated = current.copy(
            triggerRoomName = trigger.displayName,
            rooms = snapshots,
        )
        desired = updated
        if (trigger.displayName != current.triggerRoomName) {
            _state.update { it.copy(triggerRoomName = trigger.displayName) }
        }
        if (_state.value.phase == TunnelPhase.CONNECTED &&
            hasConfigDrift(updated.rooms, appliedConfigGenerations)
        ) {
            reconnectActive("服务器组配置已更新，正在重新建立组网连接")
        }
    }

    suspend fun ensureDeviceRegistered(
        token: String,
        machineId: String,
    ): RegistrationOutcome = withContext(Dispatchers.IO) {
        ensureDeviceRegisteredOnIo(token, machineId)
    }

    private suspend fun ensureDeviceRegisteredOnIo(
        token: String,
        machineId: String,
    ): RegistrationOutcome {
        if (token.isBlank() || machineId.isBlank()) {
            return RegistrationOutcome.Failed(ApiErrorKind.REJECTED, "当前设备身份无效，请重新登录后再试")
        }
        if (desired?.token == token) {
            return waitForDeviceRegistration(token, machineId)
        }

        val result = operationMutex.withLock {
            if (desired?.token == token) {
                return@withLock null
            }
            when (val existing = gateway.devices(token, machineId)) {
                is ApiResult.Success -> if (existing.value.any { it.isSelf && it.configReady }) {
                    return@withLock RegistrationOutcome.Registered
                }
                is ApiResult.Failure -> if (existing.kind.isSessionEnding()) {
                    _sessionExpired.tryEmit(token)
                    return@withLock RegistrationOutcome.Failed(
                        existing.kind,
                        "登录会话已失效，请重新登录。",
                    )
                }
            }

            val infoResult = gateway.centerInfo(token)
            val info = when (infoResult) {
                is ApiResult.Failure -> {
                    if (infoResult.kind.isSessionEnding()) _sessionExpired.tryEmit(token)
                    return@withLock RegistrationOutcome.Failed(
                        infoResult.kind,
                        if (infoResult.kind.isSessionEnding()) {
                            "登录会话已失效，请重新登录。"
                        } else {
                            infoResult.message
                        },
                    )
                }
                is ApiResult.Success -> infoResult.value
            }
            if (info.kernelVersion != REQUIRED_KERNEL_VERSION) {
                return@withLock RegistrationOutcome.Failed(
                    ApiErrorKind.PROTOCOL,
                    "中心当前不满足 EasyTier 2.7.1 组网要求，无法登记设备",
                )
            }
            val configUrl = when (val endpoint = ConfigServerEndpoint.build(info.configServer, info.username)) {
                ConfigEndpointResult.Invalid -> return@withLock RegistrationOutcome.Failed(
                    ApiErrorKind.PROTOCOL,
                    "中心下发的组网配置入口无效，无法登记设备",
                )
                is ConfigEndpointResult.Valid -> endpoint.url
            }
            bridge.stopConfigServerClient()
            if (!bridge.startConfigServerClient(configUrl, info.username.trim(), machineId)) {
                return@withLock RegistrationOutcome.Failed(
                    ApiErrorKind.NETWORK,
                    "无法连接中心配置服务，设备登记未完成",
                )
            }
            try {
                waitForDeviceRegistration(token, machineId)
            } finally {
                bridge.stopConfigServerClient()
            }
        }
        if (result == null) {
            return waitForDeviceRegistration(token, machineId)
        }
        return result
    }

    private fun beginConnect(session: DesiredNetworkSession) {
        val nextGeneration = generation.incrementAndGet()
        suppressed = false
        desired = session
        appliedConfigGenerations = emptyMap()
        cancelSessionJobs()
        _state.value = TunnelUiState(
            phase = TunnelPhase.CONNECTING,
            triggerRoomId = session.triggerRoomId,
            triggerRoomName = session.triggerRoomName,
            connectedRoomIds = emptySet(),
            message = "正在建立组网连接",
        )
        sessionJob = scope.launch { connectInternal(nextGeneration, session) }
    }

    private fun reconnectActive(
        message: String = "网络已变化，正在重新建立组网连接",
    ) {
        val current = desired ?: return
        if (suppressed) return
        val nextGeneration = generation.incrementAndGet()
        cancelSessionJobs()
        _state.value = TunnelUiState(
            phase = TunnelPhase.CONNECTING,
            triggerRoomId = current.triggerRoomId,
            triggerRoomName = current.triggerRoomName,
            connectedRoomIds = emptySet(),
            message = message,
        )
        sessionJob = scope.launch { connectInternal(nextGeneration, current) }
    }

    private suspend fun connectInternal(
        expectedGeneration: Long,
        session: DesiredNetworkSession,
    ) {
        try {
            operationMutex.withLock {
                if (!isCurrent(expectedGeneration)) return@withLock
                cleanupNativeLocked(closeVpn = false)
                if (!isCurrent(expectedGeneration)) return@withLock
                when (val attempt = attemptConnectLocked(expectedGeneration, session)) {
                    Attempt.Success -> {
                        if (!isCurrent(expectedGeneration)) return@withLock
                        appliedConfigGenerations = session.rooms
                            .mapNotNull { room ->
                                room.configGeneration
                                    .takeIf(String::isNotBlank)
                                    ?.let { room.id to it }
                            }
                            .toMap()
                        vpnGateway.showConnected()
                        _state.value = TunnelUiState(
                            phase = TunnelPhase.CONNECTED,
                            triggerRoomId = session.triggerRoomId,
                            triggerRoomName = session.triggerRoomName,
                            connectedRoomIds = session.rooms.map { it.id }.toSet(),
                            message = null,
                        )
                        launchMonitor(expectedGeneration, session)
                    }
                    is Attempt.Failure -> {
                        cleanupNativeLocked(closeVpn = true)
                        if (isCurrent(expectedGeneration)) {
                            desired = null
                            suppressed = true
                            appliedConfigGenerations = emptyMap()
                            _state.value = TunnelUiState(
                                phase = TunnelPhase.ERROR,
                                triggerRoomId = session.triggerRoomId,
                                triggerRoomName = session.triggerRoomName,
                                connectedRoomIds = emptySet(),
                                message = attempt.message,
                            )
                        }
                    }
                    Attempt.Stale -> Unit
                }
            }
        } catch (cancelled: CancellationException) {
            withContext(NonCancellable) {
                operationMutex.withLock { cleanupNativeLocked(closeVpn = false) }
            }
            throw cancelled
        } catch (_: Throwable) {
            withContext(NonCancellable) {
                operationMutex.withLock { cleanupNativeLocked(closeVpn = true) }
            }
            if (isCurrent(expectedGeneration)) {
                desired = null
                suppressed = true
                appliedConfigGenerations = emptyMap()
                _state.value = TunnelUiState(
                    phase = TunnelPhase.ERROR,
                    triggerRoomId = session.triggerRoomId,
                    triggerRoomName = session.triggerRoomName,
                    connectedRoomIds = emptySet(),
                    message = "组网连接失败，请稍后重试",
                )
            }
        }
    }

    private suspend fun attemptConnectLocked(
        expectedGeneration: Long,
        session: DesiredNetworkSession,
    ): Attempt {
        val info = when (val result = gateway.centerInfo(session.token)) {
            is ApiResult.Failure -> {
                if (result.kind.isSessionEnding()) _sessionExpired.tryEmit(session.token)
                return Attempt.Failure(
                    if (result.kind.isSessionEnding()) "登录会话已失效，请重新登录。" else result.message,
                )
            }
            is ApiResult.Success -> result.value
        }
        if (!isCurrent(expectedGeneration)) return Attempt.Stale
        if (info.kernelVersion != REQUIRED_KERNEL_VERSION) {
            return Attempt.Failure("中心当前不满足 EasyTier 2.7.1 组网要求")
        }
        val account = info.username.trim().ifBlank { session.username.trim() }
        val configUrl = when (val endpoint = ConfigServerEndpoint.build(info.configServer, account)) {
            ConfigEndpointResult.Invalid -> return Attempt.Failure("中心下发的组网配置入口无效")
            is ConfigEndpointResult.Valid -> endpoint.url
        }
        when (val synced = gateway.syncHostname(session.token, identity.machineId())) {
            is ApiResult.Failure -> if (synced.kind.isSessionEnding()) {
                _sessionExpired.tryEmit(session.token)
                return Attempt.Failure("登录会话已失效，请重新登录。")
            }
            is ApiResult.Success -> Unit
        }
        if (!isCurrent(expectedGeneration)) return Attempt.Stale
        vpnGateway.showConnecting()
        if (!bridge.startConfigServerClient(configUrl, account, identity.machineId())) {
            return Attempt.Failure("无法连接中心配置服务，请稍后重试")
        }
        if (!isCurrent(expectedGeneration)) return Attempt.Stale

        when (val ready = awaitNetworkReady(expectedGeneration, session)) {
            Attempt.Success -> Unit
            is Attempt.Failure -> return ready
            Attempt.Stale -> return Attempt.Stale
        }

        val instanceNames = session.rooms.map { it.networkName }
        val planned = bridge.getSharedTunConfig(instanceNames)
            ?: return Attempt.Failure("未取得可用的组网接口配置")
        if (!planned.covers(instanceNames, requireAddress = true)) {
            return Attempt.Failure("部分房间尚未就绪或存在地址冲突")
        }
        val spec = VpnSpec.fromBinding(planned)
            ?: return Attempt.Failure("组网接口配置无效")
        val fd = vpnGateway.establish(spec)
            ?: return Attempt.Failure("无法建立系统 VPN 接口，请确认已授予 VPN 权限")
        if (!isCurrent(expectedGeneration)) return Attempt.Stale
        val attached = bridge.attachSharedTunFd(instanceNames, fd)
            ?: return Attempt.Failure("共享组网通道绑定失败")
        if (!attached.covers(instanceNames, requireAddress = true)) {
            return Attempt.Failure("部分房间无法共享组网通道，已取消连接")
        }
        if (!bridge.isConfigServerClientConnected() || !instancesReady(instanceNames)) {
            return Attempt.Failure("组网连接尚未就绪，请稍后重试")
        }
        return Attempt.Success
    }

    private suspend fun awaitNetworkReady(
        expectedGeneration: Long,
        session: DesiredNetworkSession,
    ): Attempt {
        val instanceNames = session.rooms.map { it.networkName }
        val result = withTimeoutOrNull(readinessTimeoutMs) {
            while (isCurrent(expectedGeneration)) {
                if (bridge.isConfigServerClientConnected() && instancesReady(instanceNames)) {
                    when (val devices = gateway.devices(session.token, identity.machineId())) {
                        is ApiResult.Success -> if (devices.value.any { it.isSelf && it.configReady }) {
                            return@withTimeoutOrNull Attempt.Success
                        }
                        is ApiResult.Failure -> if (devices.kind.isSessionEnding()) {
                            _sessionExpired.tryEmit(session.token)
                            return@withTimeoutOrNull Attempt.Failure("登录会话已失效，请重新登录。")
                        }
                    }
                }
                delay(pollIntervalMs)
            }
            Attempt.Stale
        }
        return result ?: if (isCurrent(expectedGeneration)) {
            Attempt.Failure("组网连接超时，请确认房间配置后重试")
        } else {
            Attempt.Stale
        }
    }

    private suspend fun waitForDeviceRegistration(
        token: String,
        machineId: String,
    ): RegistrationOutcome {
        val outcome = withTimeoutOrNull(registrationTimeoutMs) {
            while (true) {
                when (val result = gateway.devices(token, machineId)) {
                    is ApiResult.Success -> if (result.value.any { it.isSelf && it.configReady }) {
                        return@withTimeoutOrNull RegistrationOutcome.Registered
                    }
                    is ApiResult.Failure -> if (result.kind.isSessionEnding()) {
                        _sessionExpired.tryEmit(token)
                        return@withTimeoutOrNull RegistrationOutcome.Failed(
                            result.kind,
                            "登录会话已失效，请重新登录。",
                        )
                    }
                }
                delay(registrationPollMs)
            }
            RegistrationOutcome.Registered
        }
        return outcome ?: RegistrationOutcome.Failed(
            ApiErrorKind.NETWORK,
            "当前设备尚未完成中心登记，请稍后重试",
        )
    }

    private fun launchMonitor(
        expectedGeneration: Long,
        session: DesiredNetworkSession,
    ) {
        monitorJob?.cancel()
        monitorJob = scope.launch {
            while (isActive && isCurrent(expectedGeneration) && !suppressed) {
                delay(monitorIntervalMs)
                if (!isCurrent(expectedGeneration) || suppressed) break
                val instanceNames = session.rooms.map { it.networkName }
                val healthy = bridge.isConfigServerClientConnected() && instancesReady(instanceNames)
                if (!healthy) {
                    if (isCurrent(expectedGeneration) && !suppressed) {
                        _state.update {
                            it.copy(
                                phase = TunnelPhase.CONNECTING,
                                connectedRoomIds = emptySet(),
                                message = "组网连接中断，正在重新连接",
                            )
                        }
                        scope.launch { reconnectActive("组网连接中断，正在重新连接") }
                    }
                    break
                }
            }
        }
    }

    private fun instancesReady(names: List<String>): Boolean {
        val info = NetworkInfoParser.parse(bridge.collectNetworkInfos()) ?: return false
        return names.all { name -> info[name]?.ready == true }
    }

    private suspend fun cleanupNativeLocked(closeVpn: Boolean) {
        withContext(NonCancellable) {
            runCatching { bridge.detachSharedTunFd() }
            runCatching { bridge.stopConfigServerClient() }
            if (closeVpn) {
                runCatching { vpnGateway.close() }
            }
        }
    }

    private fun cancelSessionJobs() {
        networkChangeGeneration.incrementAndGet()
        monitorJob?.cancel()
        monitorJob = null
        sessionJob?.cancel()
        sessionJob = null
    }

    private fun isCurrent(expectedGeneration: Long): Boolean =
        generation.get() == expectedGeneration && desired != null && !suppressed

    private fun connectableSnapshots(rooms: List<RoomInfo>): List<ConnectRoomSnapshot> =
        rooms.asSequence()
            .filter(::canConnectRoom)
            .filter { it.networkId.isNotBlank() && it.networkName.isNotBlank() }
            .map {
                ConnectRoomSnapshot(
                    id = it.networkId,
                    networkName = it.networkName,
                    displayName = DesiredNetworkSession.triggerName(it.displayName),
                    configGeneration = it.serverGroup?.configGeneration.orEmpty(),
                    configSynced = it.serverGroup?.configSynced ?: true,
                )
            }
            .toList()

    private fun hasConfigDrift(
        rooms: List<ConnectRoomSnapshot>,
        applied: Map<String, String>,
    ): Boolean = rooms.any { room ->
        room.configSynced &&
            room.configGeneration.isNotBlank() &&
            applied[room.id] != room.configGeneration
    }

    private sealed interface Attempt {
        data object Success : Attempt
        data class Failure(val message: String) : Attempt
        data object Stale : Attempt
    }

    private fun ApiErrorKind.isSessionEnding(): Boolean =
        this == ApiErrorKind.UNAUTHORIZED || this == ApiErrorKind.FORBIDDEN

    companion object {
        const val REQUIRED_KERNEL_VERSION = "2.7.1"
    }
}
