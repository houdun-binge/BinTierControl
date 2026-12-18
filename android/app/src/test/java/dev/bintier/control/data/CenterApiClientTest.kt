package dev.bintier.control.data

import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CenterApiClientTest {
    private var server: HttpTestServer? = null

    @After
    fun tearDown() {
        server?.close()
    }

    @Test
    fun loginSendsOnlyCredentialsAndIgnoresExtraResponseFields() = runBlocking {
        var capturedMethod = ""
        var capturedPath = ""
        var capturedAuth = ""
        var capturedBody = ""
        val baseUrl = startServer { exchange ->
            capturedMethod = exchange.method
            capturedPath = exchange.path
            capturedAuth = exchange.headers["authorization"].orEmpty()
            capturedBody = exchange.body
            TestResponse(
                200,
                """{"token":"secret-session-token","username":"alice","is_admin":true,"config_server":"udp://203.0.113.10:22020","peer_urls":["tcp://203.0.113.10:11010"],"network_secret":"top-secret","machine_id":"018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11"}""",
            )
        }
        val client = CenterApiClient(baseUrl)

        val result = client.login("alice", "pw6chars", "018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11")

        assertTrue(result is ApiResult.Success)
        result as ApiResult.Success
        assertEquals("POST", capturedMethod)
        assertEquals("/api/session", capturedPath)
        assertEquals("", capturedAuth)
        assertTrue(capturedBody.contains("\"username\":\"alice\""))
        assertTrue(capturedBody.contains("\"machine_id\":\"018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11\""))
        assertEquals("alice", result.value.username)
        assertTrue(result.value.isAdmin)
        assertEquals("secret-session-token", result.value.token)
        val rendered = result.value.toString()
        assertFalse(rendered.contains("secret-session-token"))
        assertFalse(rendered.contains("config_server"))
        assertFalse(rendered.contains("203.0.113.10"))
        assertFalse(rendered.contains("top-secret"))
        val request = CredentialsRequest("alice", "pw6chars", "device-id")
        assertFalse(request.toString().contains("pw6chars"))
        assertFalse(request.toString().contains("device-id"))
    }

    @Test
    fun registerUsesRegisterEndpoint() = runBlocking {
        var path = ""
        val baseUrl = startServer { exchange ->
            path = exchange.path
            TestResponse(200, """{"token":"t","username":"new-user","is_admin":false}""")
        }
        val client = CenterApiClient(baseUrl)

        val result = client.register("new-user", "secret6", "device")

        assertTrue(result is ApiResult.Success)
        assertEquals("/api/register", path)
    }

    @Test
    fun profileSendsBearerAndParsesWhitelistedFieldsOnly() = runBlocking {
        var authorization = ""
        var method = ""
        val baseUrl = startServer { exchange ->
            authorization = exchange.headers["authorization"].orEmpty()
            method = exchange.method
            TestResponse(
                200,
                """{
                    "username":"alice","is_admin":false,"registered_at":"2026-01-02 03:04",
                    "owned_rooms":2,"effective_max_owned_rooms":5,"room_remaining":3,
                    "room_limit_source":"tier",
                    "tier":{"tier_id":"pro","name":"Pro","description":"专业等级",
                        "max_owned_rooms":5,"max_room_members":20,"allow_all_server_groups":false,
                        "upload_bps":1000000,"download_bps":2000000,"quota_bytes":1073741824,"quota_period":"monthly"},
                    "tier_expires_at":1900000000,
                    "server_groups":[{"group_id":"g1","name":"华南节点","description":"多节点","enabled_node_count":2,"available":true,"peer_urls":["tcp://1.2.3.4:11010"]}],
                    "config_server":"udp://10.0.0.1:22020","network_secret":"secret","machine_id":"uuid","token":"token"
                }""",
            )
        }
        val client = CenterApiClient(baseUrl)

        val result = client.profile("saved-token")

        assertTrue(result is ApiResult.Success)
        result as ApiResult.Success
        assertEquals("GET", method)
        assertEquals("Bearer saved-token", authorization)
        assertEquals("alice", result.value.username)
        assertEquals(5, result.value.effectiveMaxOwnedRooms)
        assertEquals("Pro", result.value.tier.name)
        assertEquals(2, result.value.serverGroups.single().enabledNodeCount)
        val text = result.value.toString()
        assertFalse(text.contains("config_server"))
        assertFalse(text.contains("network_secret"))
        assertFalse(text.contains("10.0.0.1"))
        assertFalse(text.contains("1.2.3.4"))
    }

    @Test
    fun centerInfoUsesBearerAndKeepsConfigEndpointOutOfToString() = runBlocking {
        var method = ""
        var path = ""
        var authorization = ""
        val baseUrl = startServer { exchange ->
            method = exchange.method
            path = exchange.path
            authorization = exchange.headers["authorization"].orEmpty()
            TestResponse(
                200,
                """{
                    "username":"alice","config_server":"wss://center.example:443",
                    "kernel_version":"2.7.1","peer_urls":["tcp://203.0.113.10:11010"],
                    "machine_id":"018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11",
                    "token":"secret-session-token","network_secret":"top-secret"
                }""",
            )
        }
        val client = CenterApiClient(baseUrl)

        val result = client.centerInfo("saved-token")

        assertTrue(result is ApiResult.Success)
        result as ApiResult.Success
        assertEquals("GET", method)
        assertEquals("/api/client/center-info", path)
        assertEquals("Bearer saved-token", authorization)
        assertEquals("alice", result.value.username)
        assertEquals("wss://center.example:443", result.value.configServer)
        assertEquals("2.7.1", result.value.kernelVersion)
        val rendered = result.value.toString()
        assertFalse(rendered.contains("wss://"))
        assertFalse(rendered.contains("center.example"))
        assertFalse(rendered.contains("203.0.113.10"))
        assertFalse(rendered.contains("secret-session-token"))
        assertFalse(rendered.contains("top-secret"))
        assertFalse(rendered.contains("018f2f74"))
    }

    @Test
    fun unauthorizedErrorIsClassifiedAndSensitiveBodyIsNotExposed() = runBlocking {
        val baseUrl = startServer { exchange ->
            TestResponse(
                401,
                """{"error":"rejected tcp://203.0.113.10:11010 network_secret=top-secret machine_id 018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11"}""",
            )
        }
        val client = CenterApiClient(baseUrl)

        val result = client.profile("secret-token")

        assertTrue(result is ApiResult.Failure)
        result as ApiResult.Failure
        assertEquals(ApiErrorKind.UNAUTHORIZED, result.kind)
        assertEquals(401, result.status)
        assertFalse(result.message.contains("203.0.113.10"))
        assertFalse(result.message.contains("top-secret"))
        assertFalse(result.message.contains("018f2f74"))
        assertFalse(result.message.contains("secret-token"))
    }

    @Test
    fun safeServerErrorIsPreserved() = runBlocking {
        val baseUrl = startServer { exchange ->
            TestResponse(409, """{"error":"用户名已存在"}""")
        }
        val client = CenterApiClient(baseUrl)

        val result = client.register("alice", "secret6", "device")

        assertTrue(result is ApiResult.Failure)
        result as ApiResult.Failure
        assertEquals("用户名已存在", result.message)
        assertEquals(ApiErrorKind.REJECTED, result.kind)
    }

    @Test
    fun devicesParsesConfigReadyAndDropsSensitiveFields() = runBlocking {
        var query = ""
        val baseUrl = startServer { exchange ->
            query = exchange.path
            TestResponse(
                200,
                """{
                    "current_machine_id":"device-self",
                    "devices":[{
                        "machine_id":"device-self","name":"本机","is_self":true,
                        "config_ready":false,"client_url":"tcp://203.0.113.10:11010",
                        "network_secret":"top-secret","machine_id_secret":"018f2f74"
                    }]
                }""",
            )
        }
        val client = CenterApiClient(baseUrl)

        val result = client.devices("saved-token", "device-self")

        assertTrue(result is ApiResult.Success)
        result as ApiResult.Success
        assertTrue(query.contains("/api/client/devices"))
        assertEquals(1, result.value.size)
        assertTrue(result.value.single().isSelf)
        assertFalse(result.value.single().configReady)
        val rendered = result.value.single().toString()
        assertFalse(rendered.contains("203.0.113.10"))
        assertFalse(rendered.contains("top-secret"))
        assertFalse(rendered.contains("018f2f74"))
    }

    @Test
    fun logoutUsesDeleteAndBearer() = runBlocking {
        var method = ""
        var authorization = ""
        val baseUrl = startServer { exchange ->
            method = exchange.method
            authorization = exchange.headers["authorization"].orEmpty()
            TestResponse(204, "")
        }
        val client = CenterApiClient(baseUrl)

        client.logout("saved-token")

        assertEquals("DELETE", method)
        assertEquals("Bearer saved-token", authorization)
    }

    @Test
    fun networkErrorsNeverContainAddress() = runBlocking {
        val client = CenterApiClient("http://127.0.0.1:1")

        val result = client.profile("secret-token")

        assertTrue(result is ApiResult.Failure)
        result as ApiResult.Failure
        assertEquals(ApiErrorKind.NETWORK, result.kind)
        assertFalse(result.message.contains("127.0.0.1"))
        assertFalse(result.message.contains("secret-token"))
    }

    private fun startServer(handler: (TestRequest) -> TestResponse): String {
        val created = HttpTestServer(handler)
        server = created
        return created.baseUrl
    }
}

