package dev.bintier.control.data

import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CenterFeatureApiTest {
    private var server: HttpTestServer? = null

    @After
    fun tearDown() {
        server?.close()
    }

    @Test
    fun roomsUseDirectArrayBearerAndWhitelistFields() = runBlocking {
        var captured: TestRequest? = null
        val baseUrl = startServer { request ->
            captured = request
            TestResponse(
                200,
                """[
                    {
                      "network_id":"room-1","display_name":"研发房间","network_name":"internal-name",
                      "networking_method":"Manual","virtual_cidr":"10.144.1.0/24",
                      "virtual_ipv4":"10.144.1.2","member_count":3,"online_member_count":2,
                      "joined":true,"shared":false,"invited":false,"is_owner":true,
                      "owner_username":"alice","pending_request_count":1,"sync_failed_count":0,
                      "server_group":{"group_id":"g1","name":"华南节点","enabled_node_count":2,
                        "available":true,"peer_urls":["tcp://203.0.113.10:11010"]},
                      "peer_urls":["tcp://203.0.113.10:11010"],"network_secret":"top-secret",
                      "machine_id":"018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11",
                      "config_server":"udp://203.0.113.10:22020"
                    }
                ]""",
            )
        }
        val client = CenterApiClient(baseUrl)

        val result = client.rooms("saved-token", "current-device")

        assertTrue(result is ApiResult.Success)
        result as ApiResult.Success
        assertEquals("GET", captured?.method)
        assertEquals("/api/client/networks", captured?.path)
        assertEquals("machine_id=current-device", captured?.query)
        assertEquals("Bearer saved-token", captured?.headers?.get("authorization"))
        val room = result.value.single()
        assertEquals("研发房间", room.displayName)
        assertEquals(3L, room.memberCount)
        assertEquals(2L, room.serverGroup?.enabledNodeCount)
        assertFalse(result.value.toString().contains("top-secret"))
        assertFalse(result.value.toString().contains("203.0.113.10"))
    }

    @Test
    fun roomsAcceptServerEnvelopeAndKeepWhitelistFields() = runBlocking {
        val baseUrl = startServer {
            TestResponse(
                200,
                """{"rooms":[{"network_id":"room-1","display_name":"研发房间",
                    "joined":true,"shared":false,"is_owner":true,
                    "peer_urls":["tcp://203.0.113.10:11010"],"network_secret":"hidden"}]}""",
            )
        }
        val client = CenterApiClient(baseUrl)

        val result = client.rooms("saved-token", "current-device")

        assertTrue(result is ApiResult.Success)
        result as ApiResult.Success
        assertEquals("研发房间", result.value.single().displayName)
        assertTrue(result.value.single().joined)
        assertFalse(result.value.toString().contains("hidden"))
        assertFalse(result.value.toString().contains("203.0.113.10"))
    }

    @Test
    fun hostnameSyncPostsOnlyMachineIdAndReturnsSafeSummary() = runBlocking {
        var captured: TestRequest? = null
        val baseUrl = startServer { request ->
            captured = request
            TestResponse(
                200,
                """{
                    "hostname":"alice","checked":3,"updated":2,"failed":1,
                    "machine_id":"current-device",
                    "network_secret":"hidden",
                    "peer_urls":["tcp://203.0.113.10:11010"]
                }""",
            )
        }
        val client = CenterApiClient(baseUrl)

        val result = client.syncHostname("saved-token", "current-device")

        assertTrue(result is ApiResult.Success)
        result as ApiResult.Success
        assertEquals("POST", captured?.method)
        assertEquals("/api/client/networks/sync-hostname", captured?.path)
        assertEquals("Bearer saved-token", captured?.headers?.get("authorization"))
        assertEquals("""{"machine_id":"current-device"}""", captured?.body)
        assertEquals(3L, result.value.checked)
        assertEquals(2L, result.value.updated)
        assertEquals(1L, result.value.failed)
        val rendered = result.value.toString()
        assertFalse(rendered.contains("current-device"))
        assertFalse(rendered.contains("hidden"))
        assertFalse(rendered.contains("203.0.113.10"))
    }

    @Test
    fun createRoomPostsOnlyWhitelistedFieldsAndDecodesEnvelope() = runBlocking {
        var captured: TestRequest? = null
        val baseUrl = startServer { request ->
            captured = request
            TestResponse(
                200,
                """{"room":{"network_id":"room-2","display_name":"新房间","joined":false,
                    "shared":false,"is_owner":true,
                    "server_group":{"group_id":"g1","name":"华南节点","enabled_node_count":2,"available":true}}}""",
            )
        }
        val client = CenterApiClient(baseUrl)

        val result = client.createRoom("saved-token", "current-device", "新房间", "g1")

        assertTrue(result is ApiResult.Success)
        result as ApiResult.Success
        assertEquals("POST", captured?.method)
        assertEquals("/api/client/networks", captured?.path)
        assertEquals("Bearer saved-token", captured?.headers?.get("authorization"))
        assertTrue(captured?.body.orEmpty().contains("\"display_name\":\"新房间\""))
        assertTrue(captured?.body.orEmpty().contains("\"server_group_id\":\"g1\""))
        assertFalse(captured?.body.orEmpty().contains("peer_urls"))
        assertEquals("room-2", result.value.networkId)
        assertFalse(result.value.joined)
    }

    @Test
    fun memberPatchEncodesMemberKeyAndSendsMemberFields() = runBlocking {
        var captured: TestRequest? = null
        val baseUrl = startServer { request ->
            captured = request
            TestResponse(200, """{"ok":true,"sync_errors":2}""")
        }
        val client = CenterApiClient(baseUrl)
        val member = "share:11111111-2222-3333-4444-555555555555"

        val result = client.updateRoomMember(
            "saved-token",
            "room-1",
            member,
            "10.144.1.20",
            "财务终端",
        )

        assertTrue(result is ApiResult.Success)
        result as ApiResult.Success
        assertEquals("PATCH", captured?.method)
        assertEquals(
            "/api/client/networks/room-1/members/share%3A11111111-2222-3333-4444-555555555555",
            captured?.path,
        )
        assertEquals("Bearer saved-token", captured?.headers?.get("authorization"))
        assertTrue(captured?.body.orEmpty().contains("\"virtual_ipv4\":\"10.144.1.20\""))
        assertTrue(captured?.body.orEmpty().contains("\"note\":\"财务终端\""))
        assertEquals(2L, result.value.syncErrors)
        assertFalse(MemberUpdateRequest("10.144.1.20", "财务终端").toString().contains("10.144.1.20"))
    }

    @Test
    fun deviceRemoveSendsDeleteBodyAndDoesNotRenderMachineId() = runBlocking {
        var captured: TestRequest? = null
        val baseUrl = startServer { request ->
            captured = request
            TestResponse(200, """{"ok":true}""")
        }
        val client = CenterApiClient(baseUrl)

        val result = client.removeDevice(
            token = "saved-token",
            machineId = "22222222-3333-4444-5555-666666666666",
            block = true,
            currentMachineId = "11111111-2222-3333-4444-555555555555",
        )

        assertTrue(result is ApiResult.Success)
        result as ApiResult.Success
        assertEquals("DELETE", captured?.method)
        assertEquals("/api/client/devices/22222222-3333-4444-5555-666666666666", captured?.path)
        assertEquals("Bearer saved-token", captured?.headers?.get("authorization"))
        assertTrue(captured?.body.orEmpty().contains("\"block\":true"))
        assertTrue(captured?.body.orEmpty().contains("\"current_machine_id\":\"11111111-2222-3333-4444-555555555555\""))
        assertTrue(result.value)
        val request = DeviceRemoveRequest(true, "11111111-2222-3333-4444-555555555555")
        assertFalse(request.toString().contains("11111111"))
    }

    @Test
    fun createdInviteExposesPlaintextOnlyInCreationObjectAndRedactsToString() = runBlocking {
        var captured: TestRequest? = null
        val baseUrl = startServer { request ->
            captured = request
            TestResponse(
                200,
                """{"invite":{"invite_id":"inv-1","network_id":"room-1","max_uses":3,
                    "used_count":0,"expires_at":1900000000,"revoked":false,
                    "requires_approval":true,"created_at":1800000000},
                    "code":"ABCD-EF01-2345-6789-ABCD-EF01","network_secret":"hidden"}""",
            )
        }
        val client = CenterApiClient(baseUrl)

        val result = client.createInvite("saved-token", "room-1", 24, 3, true)

        assertTrue(result is ApiResult.Success)
        result as ApiResult.Success
        assertEquals("POST", captured?.method)
        assertEquals("/api/client/networks/room-1/invites", captured?.path)
        assertEquals("ABCD-EF01-2345-6789-ABCD-EF01", result.value.code)
        assertTrue(result.value.invite.requiresApproval)
        assertFalse(result.value.toString().contains("ABCD-EF01-2345-6789-ABCD-EF01"))
        assertFalse(result.value.toString().contains("hidden"))
        assertFalse(InviteRedeemRequest("secret-code", "machine-id").toString().contains("secret-code"))
    }

    @Test
    fun friendsDevicesAndBlockedListsUseWhitelistedModelsOnly() = runBlocking {
        val paths = mutableListOf<String>()
        val baseUrl = startServer { request ->
            paths += request.path
            when (request.path) {
                "/api/client/friends" -> TestResponse(
                    200,
                    """{"friends":[{"user_id":7,"username":"bob","online":true,"device_count":2,
                        "shared_rooms":[{"network_id":"room-1","display_name":"研发房间",
                          "state":"active","access":"connect"}],"peer_urls":["tcp://1.2.3.4:11010"]}],
                        "incoming":[{"request_id":9,"user_id":8,"username":"carol","message":"申请协作"}],
                        "outgoing":[],"network_secret":"hidden"}""",
                )
                "/api/client/devices" -> TestResponse(
                    200,
                    """{"current_machine_id":"internal-current","devices":[
                        {"machine_id":"22222222-3333-4444-5555-666666666666","name":"工作站",
                         "alias":"工作站","hostname":"office-pc","os":"Windows 11","version":"2.7.1",
                         "online":true,"is_self":false,"last_seen_time":"2026-12-18 10:00",
                         "rooms":[{"network_id":"room-1","display_name":"研发房间",
                           "virtual_ipv4":"10.144.1.20","kind":"member"}],
                         "peer_urls":["tcp://1.2.3.4:11010"]}
                      ],"config_server":"udp://1.2.3.4:22020"}""",
                )
                "/api/client/devices/blocked" -> TestResponse(
                    200,
                    """{"blocked":[{"key":"internal-blocked-key","hostname":"旧终端",
                        "blocked_time":"2026-12-18 09:00","attempt_count":3,
                        "last_attempt_time":"2026-12-18 09:30"}]}""",
                )
                else -> TestResponse(404, """{"error":"missing"}""")
            }
        }
        val client = CenterApiClient(baseUrl)

        val friends = client.friends("saved-token", "current-device")
        val devices = client.devices("saved-token", "current-device")
        val blocked = client.blockedDevices("saved-token")

        assertTrue(friends is ApiResult.Success)
        friends as ApiResult.Success
        assertEquals("bob", friends.value.friends.single().username)
        assertEquals("connect", friends.value.friends.single().sharedRooms.single().access)
        assertTrue(devices is ApiResult.Success)
        devices as ApiResult.Success
        assertEquals("工作站", devices.value.single().name)
        assertFalse(devices.value.toString().contains("22222222-3333-4444-5555-666666666666"))
        assertTrue(blocked is ApiResult.Success)
        blocked as ApiResult.Success
        assertEquals("旧终端", blocked.value.single().hostname)
        assertFalse(blocked.value.toString().contains("internal-blocked-key"))
        assertEquals(
            listOf("/api/client/friends", "/api/client/devices", "/api/client/devices/blocked"),
            paths,
        )
    }

    @Test
    fun featureErrorsAreSafeAndClassified() = runBlocking {
        val responses = ArrayDeque(
            listOf(
                TestResponse(409, """{"error":"该虚拟 IP 已被房间内其他成员占用"}"""),
                TestResponse(429, """{"error":"too many from http://127.0.0.1:18080 cookie=secret"}"""),
            ),
        )
        val baseUrl = startServer { responses.removeFirst() }
        val client = CenterApiClient(baseUrl)

        val conflict = client.updateRoomMember("saved-token", "room-1", "device:1", "10.144.1.9", "")
        val limited = client.listInvites("saved-token", "room-1")

        assertTrue(conflict is ApiResult.Failure)
        conflict as ApiResult.Failure
        assertEquals(ApiErrorKind.REJECTED, conflict.kind)
        assertEquals("该虚拟 IP 已被房间内其他成员占用", conflict.message)
        assertTrue(limited is ApiResult.Failure)
        limited as ApiResult.Failure
        assertEquals(ApiErrorKind.RATE_LIMITED, limited.kind)
        assertEquals("操作过于频繁，请稍后重试", limited.message)
        assertFalse(limited.message.contains("127.0.0.1"))
        assertFalse(limited.message.contains("secret"))
    }

    @Test
    fun friendShareAndDeviceMutationEndpointsSendExpectedRequests() = runBlocking {
        val requests = mutableListOf<TestRequest>()
        val friends = """{"friends":[],"incoming":[],"outgoing":[]}"""
        val baseUrl = startServer { request ->
            requests += request
            when (request.path) {
                "/api/client/friends/requests" -> TestResponse(200, friends)
                "/api/client/friends/requests/9/respond" -> TestResponse(200, friends)
                "/api/client/networks/room-1/share" -> TestResponse(200, friends)
                "/api/client/networks/room-1/share/7" -> TestResponse(200, friends)
                "/api/client/friends/7" -> TestResponse(200, friends)
                "/api/client/devices/machine-2/alias" ->
                    TestResponse(200, """{"ok":true,"alias":"办公室终端"}""")
                "/api/client/devices/blocked/machine-2" -> TestResponse(200, """{"ok":true}""")
                else -> TestResponse(404, """{"error":"missing"}""")
            }
        }
        val client = CenterApiClient(baseUrl)

        client.sendFriendRequest("saved-token", "bob", "申请协作")
        client.respondFriendRequest("saved-token", 9, accept = true)
        client.shareRoom("saved-token", "room-1", friendUserId = 7, access = "view")
        client.unshareRoom("saved-token", "room-1", friendUserId = 7)
        client.removeFriend("saved-token", friendUserId = 7)
        val renamed = client.renameDevice("saved-token", "machine-2", "办公室终端")
        val unblocked = client.unblockDevice("saved-token", "machine-2")

        assertTrue(renamed is ApiResult.Success)
        assertTrue(unblocked is ApiResult.Success)
        assertEquals(
            listOf(
                "POST /api/client/friends/requests",
                "POST /api/client/friends/requests/9/respond",
                "POST /api/client/networks/room-1/share",
                "DELETE /api/client/networks/room-1/share/7",
                "DELETE /api/client/friends/7",
                "PUT /api/client/devices/machine-2/alias",
                "DELETE /api/client/devices/blocked/machine-2",
            ),
            requests.map { "${it.method} ${it.path}" },
        )
        assertTrue(requests[0].body.orEmpty().contains("\"username\":\"bob\""))
        assertTrue(requests[0].body.orEmpty().contains("\"message\":\"申请协作\""))
        assertTrue(requests[1].body.orEmpty().contains("\"accept\":true"))
        assertTrue(requests[2].body.orEmpty().contains("\"friend_user_id\":7"))
        assertTrue(requests[2].body.orEmpty().contains("\"access\":\"view\""))
        assertTrue(requests[5].body.orEmpty().contains("\"alias\":\"办公室终端\""))
    }

    private fun startServer(handler: (TestRequest) -> TestResponse): String {
        val created = HttpTestServer(handler)
        server = created
        return created.baseUrl
    }
}
