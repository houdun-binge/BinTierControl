package dev.bintier.control.network

import dev.bintier.control.data.ApiErrorKind
import dev.bintier.control.data.ApiResult
import dev.bintier.control.data.CenterInfo
import dev.bintier.control.data.DeviceIdentityStore
import dev.bintier.control.data.DeviceInfo
import dev.bintier.control.data.HostnameSyncOutcome
import dev.bintier.control.data.RoomInfo
import dev.bintier.control.data.RoomServerGroupInfo
import java.util.ArrayDeque
import java.util.concurrent.CompletableFuture
import java.util.concurrent.atomic.AtomicInteger
import kotlin.coroutines.resume
import kotlin.coroutines.suspendCoroutine
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class TunnelNetworkControllerTest {
    @Test
    fun connectStartsVpnOnlyAfterReadinessAndManualDisconnectSticks() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val gateway = FakeCenterGateway()
        val bridge = FakeBridge(readyNames = linkedSetOf("net-a"))
        val vpn = FakeVpnGateway()
        val controller = controller(scope, gateway, bridge, vpn)
        val bridgeStartsAtHostnameSync = AtomicInteger(-1)
        gateway.onSyncHostname = { bridgeStartsAtHostnameSync.set(bridge.startCalls.get()) }
        try {
            controller.connectAsync("token", "alice", listOf(room("room-1", "net-a")), "room-1")

            val connected = awaitState(controller) { it.phase == TunnelPhase.CONNECTED }
            assertEquals("room-1", connected.triggerRoomId)
            assertEquals(setOf("room-1"), connected.connectedRoomIds)
            assertEquals(1, gateway.centerInfoCalls.get())
            assertEquals(1, gateway.syncHostnameCalls.get())
            assertEquals(0, bridgeStartsAtHostnameSync.get())
            assertEquals(1, vpn.establishCalls.get())
            assertEquals(1, vpn.showConnectedCalls.get())
            assertEquals(1, bridge.attachCalls.get())
            assertEquals(0, vpn.closeCalls.get())

            controller.disconnectAsync()
            val idle = awaitState(controller) { it.phase == TunnelPhase.IDLE }
            assertEquals("组网已断开", idle.message)
            assertEquals(1, vpn.closeCalls.get())
            assertTrue(bridge.detachCalls.get() >= 2)
            assertTrue(bridge.stopCalls.get() >= 2)

            val startsAfterDisconnect = bridge.startCalls.get()
            controller.syncRoomsAsync("token", listOf(room("room-1", "net-a")))
            controller.onNetworkChanged()
            delay(60)
            assertEquals(startsAfterDisconnect, bridge.startCalls.get())
            assertEquals(1, gateway.centerInfoCalls.get())
            assertEquals(TunnelPhase.IDLE, controller.state.value.phase)
        } finally {
            controller.shutdownForSession()
            delay(20)
            scope.cancel()
        }
    }

    @Test
    fun ensureDeviceRegisteredUsesConfigClientOnlyAndNeverStartsTunOrVpn() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val gateway = FakeCenterGateway().apply {
            enqueueDevices(ApiResult.Success(emptyList()))
            enqueueDevices(ApiResult.Success(listOf(selfDevice())))
        }
        val bridge = FakeBridge()
        val vpn = FakeVpnGateway()
        val controller = controller(scope, gateway, bridge, vpn)
        try {
            val outcome = controller.ensureDeviceRegistered("token", "machine-id")

            assertTrue(outcome is RegistrationOutcome.Registered)
            assertEquals(1, bridge.startCalls.get())
            assertEquals("tcp://127.0.0.1:22020/alice", bridge.lastConfigUrl)
            assertEquals("alice", bridge.lastHostname)
            assertEquals("machine-id", bridge.lastMachineId)
            assertTrue(bridge.stopCalls.get() >= 1)
            assertEquals(0, bridge.getConfigCalls.get())
            assertEquals(0, bridge.attachCalls.get())
            assertEquals(0, vpn.showConnectingCalls.get())
            assertEquals(0, vpn.establishCalls.get())
            assertEquals(TunnelPhase.IDLE, controller.state.value.phase)

            val again = controller.ensureDeviceRegistered("token", "machine-id")
            assertTrue(again is RegistrationOutcome.Registered)
            assertEquals(1, bridge.startCalls.get())
            assertEquals(0, vpn.establishCalls.get())
        } finally {
            controller.shutdownForSession()
            delay(20)
            scope.cancel()
        }
    }

    @Test
    fun ensureDeviceRegisteredWaitsForManagedConfigRevisionBeforeReturning() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val pending = ApiResult.Success(
            listOf(DeviceInfo(machineId = "self-machine", isSelf = true, configReady = false)),
        )
        val gateway = FakeCenterGateway().apply {
            enqueueDevices(pending)
            enqueueDevices(pending)
            enqueueDevices(ApiResult.Success(listOf(selfDevice())))
        }
        val bridge = FakeBridge()
        val vpn = FakeVpnGateway()
        val controller = controller(scope, gateway, bridge, vpn)
        try {
            val outcome = controller.ensureDeviceRegistered("token", "machine-id")

            assertTrue(outcome is RegistrationOutcome.Registered)
            assertEquals(1, bridge.startCalls.get())
            assertTrue(bridge.stopCalls.get() >= 1)
            assertEquals(0, vpn.establishCalls.get())
            assertEquals(TunnelPhase.IDLE, controller.state.value.phase)
        } finally {
            controller.shutdownForSession()
            delay(20)
            scope.cancel()
        }
    }

    @Test
    fun ensureDeviceRegisteredFailsBeforeConfigClientWhenKernelIsNot271() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val gateway = FakeCenterGateway().apply {
            enqueueDevices(ApiResult.Success(emptyList()))
            centerInfoResult = ApiResult.Success(
                CenterInfo(
                    username = "alice",
                    configServer = "tcp://127.0.0.1:22020",
                    kernelVersion = "2.6.4",
                ),
            )
        }
        val bridge = FakeBridge()
        val vpn = FakeVpnGateway()
        val controller = controller(scope, gateway, bridge, vpn)
        try {
            val outcome = controller.ensureDeviceRegistered("token", "machine-id")

            assertTrue(outcome is RegistrationOutcome.Failed)
            outcome as RegistrationOutcome.Failed
            assertTrue(outcome.message.contains("2.7.1"))
            assertFalse(outcome.message.contains("127.0.0.1"))
            assertEquals(0, bridge.startCalls.get())
            assertEquals(0, vpn.establishCalls.get())
        } finally {
            controller.shutdownForSession()
            delay(20)
            scope.cancel()
        }
    }

    @Test
    fun disconnectDuringBlockedCenterInfoNeverLetsStaleResultReachConnected() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val gate = CompletableFuture<Unit>()
        val gateway = FakeCenterGateway().apply { centerInfoGate = gate }
        val bridge = FakeBridge(readyNames = linkedSetOf("net-a"))
        val vpn = FakeVpnGateway()
        val controller = controller(scope, gateway, bridge, vpn)
        try {
            controller.connectAsync("token", "alice", listOf(room("room-1", "net-a")), "room-1")
            awaitCondition { gateway.centerInfoCalls.get() == 1 }

            controller.disconnectAsync()
            awaitCondition { controller.state.value.phase == TunnelPhase.DISCONNECTING }
            gate.complete(Unit)
            val idle = awaitState(controller) { it.phase == TunnelPhase.IDLE }
            delay(60)

            assertEquals(TunnelPhase.IDLE, idle.phase)
            assertEquals(TunnelPhase.IDLE, controller.state.value.phase)
            assertEquals(0, vpn.establishCalls.get())
            assertTrue(vpn.closeCalls.get() >= 1)
        } finally {
            controller.shutdownForSession()
            delay(20)
            scope.cancel()
        }
    }

    @Test
    fun newestConnectWinsWhenTwoConnectionsRaceThenReconnectSucceeds() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val gate = CompletableDeferred<Unit>()
        val gateway = FakeCenterGateway().apply { firstCenterInfoGate = gate }
        val bridge = FakeBridge(readyNames = linkedSetOf("net-a", "net-b"))
        val vpn = FakeVpnGateway()
        val controller = controller(scope, gateway, bridge, vpn)
        val rooms = listOf(room("room-1", "net-a"), room("room-2", "net-b"))
        try {
            controller.connectAsync("token", "alice", rooms, "room-1")
            awaitCondition { gateway.centerInfoCalls.get() == 1 }
            controller.connectAsync("token", "alice", rooms, "room-2")
            val connected = awaitState(controller) {
                it.phase == TunnelPhase.CONNECTED && it.triggerRoomId == "room-2"
            }
            assertEquals(setOf("room-1", "room-2"), connected.connectedRoomIds)
            assertEquals(1, vpn.establishCalls.get())

            controller.disconnectAsync()
            awaitState(controller) { it.phase == TunnelPhase.IDLE }
            controller.connectAsync("token", "alice", rooms, "room-1")
            val reconnected = awaitState(controller) {
                it.phase == TunnelPhase.CONNECTED && it.triggerRoomId == "room-1"
            }
            assertEquals(setOf("room-1", "room-2"), reconnected.connectedRoomIds)
            assertEquals(2, vpn.establishCalls.get())
        } finally {
            controller.shutdownForSession()
            delay(20)
            scope.cancel()
        }
    }

    @Test
    fun unauthorizedCenterResponseEmitsExpiredAndLeavesSafeError() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val gateway = FakeCenterGateway().apply {
            centerInfoResult = ApiResult.Failure(ApiErrorKind.UNAUTHORIZED, "raw unauthorized", 401)
        }
        val bridge = FakeBridge(readyNames = linkedSetOf("net-a"))
        val vpn = FakeVpnGateway()
        val controller = controller(scope, gateway, bridge, vpn)
        try {
            val expired = async(start = CoroutineStart.UNDISPATCHED) {
                withTimeout(1_500) { controller.sessionExpired.first() }
            }
            controller.connectAsync("token", "alice", listOf(room("room-1", "net-a")), "room-1")

            val error = awaitState(controller) { it.phase == TunnelPhase.ERROR }
            assertEquals("token", expired.await())
            assertEquals("登录会话已失效，请重新登录。", error.message)
            assertEquals(0, vpn.establishCalls.get())
            assertFalse(error.toString().contains("raw unauthorized"))

            val calls = gateway.centerInfoCalls.get()
            controller.onNetworkChanged()
            controller.syncRoomsAsync("token", listOf(room("room-1", "net-a")))
            delay(60)
            assertEquals(calls, gateway.centerInfoCalls.get())
        } finally {
            controller.shutdownForSession()
            delay(20)
            scope.cancel()
        }
    }

    @Test
    fun unauthorizedHostnameSyncExpiresSessionBeforeStartingConfigClient() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val gateway = FakeCenterGateway().apply {
            syncHostnameResult = ApiResult.Failure(
                ApiErrorKind.UNAUTHORIZED,
                "raw unauthorized",
                401,
            )
        }
        val bridge = FakeBridge(readyNames = linkedSetOf("net-a"))
        val vpn = FakeVpnGateway()
        val controller = controller(scope, gateway, bridge, vpn)
        try {
            val expired = async(start = CoroutineStart.UNDISPATCHED) {
                withTimeout(1_500) { controller.sessionExpired.first() }
            }
            controller.connectAsync("token", "alice", listOf(room("room-1", "net-a")), "room-1")

            val error = awaitState(controller) { it.phase == TunnelPhase.ERROR }
            assertEquals("token", expired.await())
            assertEquals("登录会话已失效，请重新登录。", error.message)
            assertEquals(1, gateway.syncHostnameCalls.get())
            assertEquals(0, bridge.startCalls.get())
            assertEquals(0, vpn.establishCalls.get())
            assertFalse(error.toString().contains("raw unauthorized"))
        } finally {
            controller.shutdownForSession()
            delay(20)
            scope.cancel()
        }
    }

    @Test
    fun hostnameSyncFailureDoesNotBlockConnection() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val gateway = FakeCenterGateway().apply {
            syncHostnameResult = ApiResult.Failure(ApiErrorKind.NETWORK, "raw network failure")
        }
        val bridge = FakeBridge(readyNames = linkedSetOf("net-a"))
        val vpn = FakeVpnGateway()
        val controller = controller(scope, gateway, bridge, vpn)
        try {
            controller.connectAsync("token", "alice", listOf(room("room-1", "net-a")), "room-1")

            val connected = awaitState(controller) { it.phase == TunnelPhase.CONNECTED }
            assertEquals(1, gateway.syncHostnameCalls.get())
            assertEquals(1, bridge.startCalls.get())
            assertEquals(1, vpn.establishCalls.get())
            assertFalse(connected.toString().contains("raw network failure"))
        } finally {
            controller.shutdownForSession()
            delay(20)
            scope.cancel()
        }
    }

    @Test
    fun roomMembershipChangesReconnectAndMissingTriggerDisconnects() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val gateway = FakeCenterGateway()
        val bridge = FakeBridge(readyNames = linkedSetOf("net-a", "net-b"))
        val vpn = FakeVpnGateway()
        val controller = controller(scope, gateway, bridge, vpn)
        val roomA = room("room-1", "net-a")
        val roomB = room("room-2", "net-b")
        try {
            controller.connectAsync("token", "alice", listOf(roomA, roomB), "room-1")
            awaitState(controller) { it.phase == TunnelPhase.CONNECTED }

            controller.syncRoomsAsync("token", listOf(roomA))
            val connected = awaitState(controller) {
                it.phase == TunnelPhase.CONNECTED &&
                    gateway.centerInfoCalls.get() >= 2 &&
                    it.connectedRoomIds == setOf("room-1")
            }
            assertEquals(setOf("room-1"), connected.connectedRoomIds)
            assertEquals(2, vpn.establishCalls.get())
            assertEquals(0, vpn.closeCalls.get())

            controller.syncRoomsAsync("token", emptyList())
            val idle = awaitState(controller) { it.phase == TunnelPhase.IDLE }
            assertTrue(idle.message.orEmpty().contains("已退出或不可用"))
            assertEquals(1, vpn.closeCalls.get())
            assertTrue(controller.state.value.connectedRoomIds.isEmpty())
        } finally {
            controller.shutdownForSession()
            delay(20)
            scope.cancel()
        }
    }

    @Test
    fun serverGroupGenerationReloadsOnlyAfterOfficialConfigIsSynced() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val gateway = FakeCenterGateway()
        val bridge = FakeBridge(readyNames = linkedSetOf("net-a"))
        val vpn = FakeVpnGateway()
        val controller = controller(scope, gateway, bridge, vpn)
        try {
            controller.connectAsync(
                "token",
                "alice",
                listOf(room("room-1", "net-a", "generation-1", synced = true)),
                "room-1",
            )
            awaitState(controller) { it.phase == TunnelPhase.CONNECTED }
            assertEquals(1, vpn.establishCalls.get())

            controller.syncRoomsAsync(
                "token",
                listOf(room("room-1", "net-a", "generation-2", synced = false)),
            )
            delay(80)
            assertEquals(1, vpn.establishCalls.get())
            assertEquals(1, gateway.centerInfoCalls.get())
            assertEquals(TunnelPhase.CONNECTED, controller.state.value.phase)

            controller.syncRoomsAsync(
                "token",
                listOf(room("room-1", "net-a", "generation-2", synced = true)),
            )
            awaitCondition {
                vpn.establishCalls.get() == 2 &&
                    gateway.centerInfoCalls.get() == 2 &&
                    controller.state.value.phase == TunnelPhase.CONNECTED
            }
            assertEquals(0, vpn.closeCalls.get())

            controller.syncRoomsAsync(
                "token",
                listOf(room("room-1", "net-a", "generation-2", synced = true)),
            )
            delay(80)
            assertEquals(2, vpn.establishCalls.get())
        } finally {
            controller.shutdownForSession()
            delay(20)
            scope.cancel()
        }
    }

    @Test
    fun serverGroupGenerationNeverReconnectsAfterManualDisconnect() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val gateway = FakeCenterGateway()
        val bridge = FakeBridge(readyNames = linkedSetOf("net-a"))
        val vpn = FakeVpnGateway()
        val controller = controller(scope, gateway, bridge, vpn)
        try {
            controller.connectAsync(
                "token",
                "alice",
                listOf(room("room-1", "net-a", "generation-1", synced = true)),
                "room-1",
            )
            awaitState(controller) { it.phase == TunnelPhase.CONNECTED }

            controller.disconnectAsync()
            awaitState(controller) { it.phase == TunnelPhase.IDLE }
            val callsAfterDisconnect = gateway.centerInfoCalls.get()
            controller.syncRoomsAsync(
                "token",
                listOf(room("room-1", "net-a", "generation-2", synced = true)),
            )
            delay(100)

            assertEquals(callsAfterDisconnect, gateway.centerInfoCalls.get())
            assertEquals(1, vpn.establishCalls.get())
            assertEquals(TunnelPhase.IDLE, controller.state.value.phase)
        } finally {
            controller.shutdownForSession()
            delay(20)
            scope.cancel()
        }
    }

    @Test
    fun networkChangeReconnectsWithoutReleasingActiveVpnService() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val gateway = FakeCenterGateway()
        val bridge = FakeBridge(readyNames = linkedSetOf("net-a"))
        val vpn = FakeVpnGateway()
        val controller = controller(scope, gateway, bridge, vpn)
        try {
            controller.connectAsync("token", "alice", listOf(room("room-1", "net-a")), "room-1")
            awaitState(controller) { it.phase == TunnelPhase.CONNECTED }

            controller.onNetworkChanged()
            awaitCondition {
                gateway.centerInfoCalls.get() >= 2 &&
                    controller.state.value.phase == TunnelPhase.CONNECTED
            }
            assertEquals(2, vpn.establishCalls.get())
            assertEquals(0, vpn.closeCalls.get())

            controller.onVpnRevoked()
            val error = awaitState(controller) { it.phase == TunnelPhase.ERROR }
            assertTrue(error.message.orEmpty().contains("系统已撤销 VPN 权限"))
            assertEquals(1, vpn.closeCalls.get())
        } finally {
            controller.shutdownForSession()
            delay(20)
            scope.cancel()
        }
    }

    @Test
    fun monitorDetectsDroppedConnectionAndReconnects() = runBlocking {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val gateway = FakeCenterGateway()
        val bridge = FakeBridge(readyNames = linkedSetOf("net-a"))
        val vpn = FakeVpnGateway()
        val controller = controller(
            scope = scope,
            gateway = gateway,
            bridge = bridge,
            vpn = vpn,
            monitorIntervalMs = 30,
        )
        try {
            controller.connectAsync("token", "alice", listOf(room("room-1", "net-a")), "room-1")
            awaitState(controller) { it.phase == TunnelPhase.CONNECTED }

            bridge.configConnected = false
            awaitCondition {
                gateway.centerInfoCalls.get() >= 2 &&
                    controller.state.value.phase == TunnelPhase.CONNECTED
            }
            assertEquals(2, vpn.establishCalls.get())
            assertEquals(0, vpn.closeCalls.get())
        } finally {
            controller.shutdownForSession()
            delay(20)
            scope.cancel()
        }
    }

    private fun controller(
        scope: CoroutineScope,
        gateway: FakeCenterGateway,
        bridge: FakeBridge,
        vpn: FakeVpnGateway,
        monitorIntervalMs: Long = 5_000,
    ): TunnelNetworkController = TunnelNetworkController(
        scope = scope,
        gateway = gateway,
        bridge = bridge,
        vpnGateway = vpn,
        identity = object : DeviceIdentityStore {
            override fun machineId(): String = "self-machine"
        },
        pollIntervalMs = 10,
        readinessTimeoutMs = 500,
        monitorIntervalMs = monitorIntervalMs,
        registrationPollMs = 10,
        registrationTimeoutMs = 500,
        networkChangeDebounceMs = 15,
    )

    private fun room(
        id: String,
        networkName: String,
        generation: String = "",
        synced: Boolean = true,
    ): RoomInfo = RoomInfo(
        networkId = id,
        displayName = "房间 $id",
        networkName = networkName,
        joined = true,
        shared = false,
        serverGroup = if (generation.isBlank()) {
            null
        } else {
            RoomServerGroupInfo(
                groupId = "group-1",
                name = "华南节点",
                enabledNodeCount = 2,
                available = true,
                configGeneration = generation,
                configSynced = synced,
            )
        },
    )

    private fun selfDevice(): DeviceInfo = DeviceInfo(
        machineId = "self-machine",
        name = "本机",
        isSelf = true,
    )

    private suspend fun awaitState(
        controller: TunnelNetworkController,
        timeoutMs: Long = 2_000,
        predicate: (TunnelUiState) -> Boolean,
    ): TunnelUiState {
        val deadline = System.nanoTime() + timeoutMs * 1_000_000
        while (System.nanoTime() < deadline) {
            controller.state.value.takeIf(predicate)?.let { return it }
            delay(5)
        }
        fail("等待组网状态超时：${controller.state.value}")
        error("unreachable")
    }

    private suspend fun awaitCondition(
        timeoutMs: Long = 2_000,
        predicate: () -> Boolean,
    ) {
        val deadline = System.nanoTime() + timeoutMs * 1_000_000
        while (System.nanoTime() < deadline) {
            if (predicate()) return
            delay(5)
        }
        fail("等待条件超时")
    }

    private class FakeCenterGateway : NetworkCenterGateway {
        @Volatile
        var centerInfoResult: ApiResult<CenterInfo> = ApiResult.Success(
            CenterInfo(
                username = "alice",
                configServer = "tcp://127.0.0.1:22020",
                kernelVersion = "2.7.1",
            ),
        )

        @Volatile
        var centerInfoGate: CompletableFuture<Unit>? = null

        @Volatile
        var firstCenterInfoGate: CompletableDeferred<Unit>? = null

        val centerInfoCalls = AtomicInteger(0)
        val syncHostnameCalls = AtomicInteger(0)
        @Volatile
        var syncHostnameResult: ApiResult<HostnameSyncOutcome> =
            ApiResult.Success(HostnameSyncOutcome(hostname = "alice", checked = 1))
        @Volatile
        var onSyncHostname: (() -> Unit)? = null
        private val firstGateUsed = java.util.concurrent.atomic.AtomicBoolean(false)
        private val deviceResponses = ArrayDeque<ApiResult<List<DeviceInfo>>>()
        private var defaultDevicesResult: ApiResult<List<DeviceInfo>> =
            ApiResult.Success(listOf(DeviceInfo(machineId = "self-machine", isSelf = true)))

        fun enqueueDevices(result: ApiResult<List<DeviceInfo>>) {
            synchronized(deviceResponses) { deviceResponses.addLast(result) }
        }

        override suspend fun centerInfo(token: String): ApiResult<CenterInfo> {
            centerInfoCalls.incrementAndGet()
            val firstGate = firstCenterInfoGate
            if (firstGate != null && firstGateUsed.compareAndSet(false, true)) {
                firstGate.await()
            }
            val gate = centerInfoGate
            if (gate == null) return centerInfoResult
            return suspendCoroutine { continuation ->
                gate.whenComplete { _, _ -> continuation.resume(centerInfoResult) }
            }
        }

        override suspend fun devices(
            token: String,
            machineId: String,
        ): ApiResult<List<DeviceInfo>> {
            synchronized(deviceResponses) {
                return if (deviceResponses.isEmpty()) {
                    defaultDevicesResult
                } else {
                    deviceResponses.removeFirst()
                }
            }
        }

        override suspend fun syncHostname(
            token: String,
            machineId: String,
        ): ApiResult<HostnameSyncOutcome> {
            syncHostnameCalls.incrementAndGet()
            onSyncHostname?.invoke()
            return syncHostnameResult
        }
    }

    private class FakeBridge(readyNames: LinkedHashSet<String> = linkedSetOf()) : EasyTierBridge {
        @Volatile
        var readyNames: Set<String> = readyNames

        @Volatile
        var configConnected: Boolean = false

        @Volatile
        var lastConfigUrl: String? = null

        @Volatile
        var lastHostname: String? = null

        @Volatile
        var lastMachineId: String? = null

        val startCalls = AtomicInteger(0)
        val stopCalls = AtomicInteger(0)
        val getConfigCalls = AtomicInteger(0)
        val attachCalls = AtomicInteger(0)
        val detachCalls = AtomicInteger(0)

        override fun startConfigServerClient(
            configServerUrl: String,
            hostname: String,
            machineId: String,
        ): Boolean {
            startCalls.incrementAndGet()
            lastConfigUrl = configServerUrl
            lastHostname = hostname
            lastMachineId = machineId
            configConnected = true
            return true
        }

        override fun stopConfigServerClient(): Boolean {
            stopCalls.incrementAndGet()
            configConnected = false
            return true
        }

        override fun isConfigServerClientConnected(): Boolean = configConnected

        override fun collectNetworkInfos(): String {
            val entries = readyNames.mapIndexed { index, name ->
                """"$name":{"running":true,"my_node_info":{"virtual_ipv4":{"address":{"addr":${167772161 + index}},"network_length":24}}}"""
            }.joinToString(",")
            return """{"map":{$entries}}"""
        }

        override fun getSharedTunConfig(instanceNames: List<String>): TunBinding {
            getConfigCalls.incrementAndGet()
            return binding(instanceNames)
        }

        override fun attachSharedTunFd(instanceNames: List<String>, fd: Int): TunBinding {
            attachCalls.incrementAndGet()
            return binding(instanceNames)
        }

        override fun detachSharedTunFd(): Boolean {
            detachCalls.incrementAndGet()
            return true
        }

        private fun binding(names: List<String>): TunBinding = TunBinding(
            attached = names,
            rejected = emptyList(),
            addresses = names.mapIndexed { index, _ -> "10.20.$index.2/24" },
            routes = names.mapIndexed { index, _ -> "10.20.$index.0/24" },
            dns = null,
        )
    }

    private class FakeVpnGateway : VpnGateway {
        val showConnectingCalls = AtomicInteger(0)
        val establishCalls = AtomicInteger(0)
        val showConnectedCalls = AtomicInteger(0)
        val closeCalls = AtomicInteger(0)

        @Volatile
        var lastSpec: VpnSpec? = null

        override suspend fun establish(spec: VpnSpec): Int? {
            establishCalls.incrementAndGet()
            lastSpec = spec
            return 42
        }

        override suspend fun close() {
            closeCalls.incrementAndGet()
        }

        override suspend fun showConnecting() {
            showConnectingCalls.incrementAndGet()
        }

        override suspend fun showConnected() {
            showConnectedCalls.incrementAndGet()
        }
    }
}
