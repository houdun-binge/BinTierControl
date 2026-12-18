package dev.bintier.control.data

import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.InetSocketAddress
import java.net.Socket
import java.net.URI
import java.net.URL
import java.net.URLEncoder
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLPeerUnverifiedException
import javax.net.ssl.SSLSocket
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

val CenterJson: Json = Json {
    ignoreUnknownKeys = true
    explicitNulls = false
    encodeDefaults = true
}

class CenterApiClient(
    private val baseUrl: String,
    private val json: Json = CenterJson,
    private val openConnection: (URL) -> HttpURLConnection = { it.openConnection() as HttpURLConnection },
) : CenterGateway {
    override suspend fun login(
        username: String,
        password: String,
        machineId: String,
    ): ApiResult<SessionPayload> = postCredentials("/api/session", username, password, machineId)

    override suspend fun register(
        username: String,
        password: String,
        machineId: String,
    ): ApiResult<SessionPayload> = postCredentials("/api/register", username, password, machineId)

    override suspend fun profile(token: String): ApiResult<Profile> =
        decodeSuccess(request("GET", "/api/client/profile", token = token, body = null))

    override suspend fun centerInfo(token: String): ApiResult<CenterInfo> =
        decodeSuccess(request("GET", "/api/client/center-info", token = token, body = null))

    override suspend fun logout(token: String) {
        request("DELETE", "/api/session", token = token, body = null)
    }

    override suspend fun rooms(token: String, machineId: String): ApiResult<List<RoomInfo>> =
        decodeRoomList(
            request(
                "GET",
                "/api/client/networks",
                token = token,
                body = null,
                query = listOf("machine_id" to machineId),
            ),
        )

    override suspend fun syncHostname(
        token: String,
        machineId: String,
    ): ApiResult<HostnameSyncOutcome> = decodeSuccess(
        request(
            "POST",
            "/api/client/networks/sync-hostname",
            token = token,
            body = json.encodeToString(MachineRequest(machineId)),
        ),
    )

    override suspend fun createRoom(
        token: String,
        machineId: String,
        displayName: String,
        serverGroupId: String,
    ): ApiResult<RoomInfo> {
        val body = json.encodeToString(RoomCreateRequest(machineId, displayName, serverGroupId))
        return decodeSuccess<RoomEnvelope>(
            request("POST", "/api/client/networks", token = token, body = body),
        ).mapSuccess { it.room }
    }

    override suspend fun renameRoom(
        token: String,
        roomId: String,
        machineId: String,
        displayName: String,
    ): ApiResult<RoomInfo> {
        val body = json.encodeToString(RoomRenameRequest(displayName))
        return decodeSuccess<RoomEnvelope>(
            request(
                "PUT",
                "/api/client/networks/${segment(roomId)}",
                token = token,
                body = body,
                query = listOf("machine_id" to machineId),
            ),
        ).mapSuccess { it.room }
    }

    override suspend fun deleteRoom(token: String, roomId: String): ApiResult<Boolean> =
        decodeSuccess<OkOutcome>(
            request("DELETE", "/api/client/networks/${segment(roomId)}", token = token, body = null),
        ).mapSuccess { it.ok }

    override suspend fun joinRoom(
        token: String,
        roomId: String,
        machineId: String,
    ): ApiResult<RoomInfo> = decodeSuccess<RoomEnvelope>(
        request(
            "POST",
            "/api/client/networks/${segment(roomId)}/join",
            token = token,
            body = json.encodeToString(MachineRequest(machineId)),
        ),
    ).mapSuccess { it.room }

    override suspend fun leaveRoom(
        token: String,
        roomId: String,
        machineId: String,
    ): ApiResult<RoomInfo> = decodeSuccess<RoomEnvelope>(
        request(
            "POST",
            "/api/client/networks/${segment(roomId)}/leave",
            token = token,
            body = json.encodeToString(MachineRequest(machineId)),
        ),
    ).mapSuccess { it.room }

    override suspend fun redeemInvite(
        token: String,
        code: String,
        machineId: String,
    ): ApiResult<RoomInfo> = decodeSuccess<RoomEnvelope>(
        request(
            "POST",
            "/api/client/invites/redeem",
            token = token,
            body = json.encodeToString(InviteRedeemRequest(code, machineId)),
        ),
    ).mapSuccess { it.room }

    override suspend fun rotateRoomSecret(
        token: String,
        roomId: String,
    ): ApiResult<RotateSecretOutcome> = decodeSuccess(
        request(
            "POST",
            "/api/client/networks/${segment(roomId)}/rotate-secret",
            token = token,
            body = "{}",
        ),
    )

    override suspend fun roomMembers(
        token: String,
        roomId: String,
        machineId: String,
    ): ApiResult<RoomMembersInfo> = decodeSuccess(
        request(
            "GET",
            "/api/client/networks/${segment(roomId)}/members",
            token = token,
            body = null,
            query = listOf("machine_id" to machineId),
        ),
    )

    override suspend fun updateRoomMember(
        token: String,
        roomId: String,
        memberKey: String,
        virtualIpv4: String,
        note: String,
    ): ApiResult<SyncCountOutcome> = decodeSuccess(
        request(
            "PATCH",
            "/api/client/networks/${segment(roomId)}/members/${segment(memberKey)}",
            token = token,
            body = json.encodeToString(MemberUpdateRequest(virtualIpv4, note)),
        ),
    )

    override suspend fun removeRoomMember(
        token: String,
        roomId: String,
        memberKey: String,
    ): ApiResult<Boolean> = decodeSuccess<OkOutcome>(
        request(
            "DELETE",
            "/api/client/networks/${segment(roomId)}/members/${segment(memberKey)}",
            token = token,
            body = null,
        ),
    ).mapSuccess { it.ok }

    override suspend fun createInvite(
        token: String,
        roomId: String,
        expiresHours: Int,
        maxUses: Int,
        requiresApproval: Boolean,
    ): ApiResult<CreatedRoomInvite> = decodeSuccess(
        request(
            "POST",
            "/api/client/networks/${segment(roomId)}/invites",
            token = token,
            body = json.encodeToString(InviteCreateRequest(expiresHours, maxUses, requiresApproval)),
        ),
    )

    override suspend fun listInvites(
        token: String,
        roomId: String,
    ): ApiResult<List<RoomInviteInfo>> = decodeSuccess<RoomInviteListResponse>(
        request(
            "GET",
            "/api/client/networks/${segment(roomId)}/invites",
            token = token,
            body = null,
        ),
    ).mapSuccess { it.invites }

    override suspend fun revokeInvite(
        token: String,
        roomId: String,
        inviteId: String,
    ): ApiResult<Boolean> = decodeSuccess<InviteRevokeOutcome>(
        request(
            "DELETE",
            "/api/client/networks/${segment(roomId)}/invites/${segment(inviteId)}",
            token = token,
            body = null,
        ),
    ).mapSuccess { it.ok }

    override suspend fun inviteUses(
        token: String,
        roomId: String,
        inviteId: String,
    ): ApiResult<List<InviteUseInfo>> = decodeSuccess<InviteUsesResponse>(
        request(
            "GET",
            "/api/client/networks/${segment(roomId)}/invites/${segment(inviteId)}/uses",
            token = token,
            body = null,
        ),
    ).mapSuccess { it.uses }

    override suspend fun approveRoomShare(
        token: String,
        roomId: String,
        shareId: String,
    ): ApiResult<SyncCountOutcome> = decodeSuccess(
        request(
            "POST",
            "/api/client/networks/${segment(roomId)}/shares/${segment(shareId)}/approve",
            token = token,
            body = "{}",
        ),
    )

    override suspend fun rejectRoomShare(
        token: String,
        roomId: String,
        shareId: String,
    ): ApiResult<Boolean> = decodeSuccess<OkOutcome>(
        request(
            "POST",
            "/api/client/networks/${segment(roomId)}/shares/${segment(shareId)}/reject",
            token = token,
            body = "{}",
        ),
    ).mapSuccess { it.ok }

    override suspend fun resyncRoomShares(
        token: String,
        roomId: String,
    ): ApiResult<ShareResyncOutcome> = decodeSuccess(
        request(
            "POST",
            "/api/client/networks/${segment(roomId)}/shares/resync",
            token = token,
            body = "{}",
        ),
    )

    override suspend fun friends(token: String, machineId: String): ApiResult<FriendsInfo> =
        decodeSuccess(
            request(
                "GET",
                "/api/client/friends",
                token = token,
                body = null,
                query = listOf("machine_id" to machineId),
            ),
        )

    override suspend fun sendFriendRequest(
        token: String,
        username: String,
        message: String?,
    ): ApiResult<FriendsInfo> = decodeSuccess(
        request(
            "POST",
            "/api/client/friends/requests",
            token = token,
            body = json.encodeToString(FriendRequestCreate(username, message?.takeIf { it.isNotBlank() })),
        ),
    )

    override suspend fun respondFriendRequest(
        token: String,
        requestId: Long,
        accept: Boolean,
    ): ApiResult<FriendsInfo> = decodeSuccess(
        request(
            "POST",
            "/api/client/friends/requests/$requestId/respond",
            token = token,
            body = json.encodeToString(FriendRespondRequest(accept)),
        ),
    )

    override suspend fun removeFriend(token: String, friendUserId: Long): ApiResult<FriendsInfo> =
        decodeSuccess(
            request(
                "DELETE",
                "/api/client/friends/$friendUserId",
                token = token,
                body = null,
            ),
        )

    override suspend fun shareRoom(
        token: String,
        roomId: String,
        friendUserId: Long,
        access: String,
    ): ApiResult<FriendsInfo> = decodeSuccess(
        request(
            "POST",
            "/api/client/networks/${segment(roomId)}/share",
            token = token,
            body = json.encodeToString(RoomShareRequest(friendUserId, access)),
        ),
    )

    override suspend fun unshareRoom(
        token: String,
        roomId: String,
        friendUserId: Long,
    ): ApiResult<FriendsInfo> = decodeSuccess(
        request(
            "DELETE",
            "/api/client/networks/${segment(roomId)}/share/$friendUserId",
            token = token,
            body = null,
        ),
    )

    override suspend fun devices(token: String, machineId: String): ApiResult<List<DeviceInfo>> =
        decodeSuccess<DeviceListResponse>(
            request(
                "GET",
                "/api/client/devices",
                token = token,
                body = null,
                query = listOf("machine_id" to machineId),
            ),
        ).mapSuccess { it.devices }

    override suspend fun renameDevice(
        token: String,
        machineId: String,
        alias: String,
    ): ApiResult<DeviceAliasOutcome> = decodeSuccess(
        request(
            "PUT",
            "/api/client/devices/${segment(machineId)}/alias",
            token = token,
            body = json.encodeToString(DeviceAliasRequest(alias)),
        ),
    )

    override suspend fun removeDevice(
        token: String,
        machineId: String,
        block: Boolean,
        currentMachineId: String,
    ): ApiResult<Boolean> = decodeSuccess<OkOutcome>(
        request(
            "DELETE",
            "/api/client/devices/${segment(machineId)}",
            token = token,
            body = json.encodeToString(DeviceRemoveRequest(block, currentMachineId)),
        ),
    ).mapSuccess { it.ok }

    override suspend fun blockedDevices(token: String): ApiResult<List<BlockedDeviceInfo>> =
        decodeSuccess<BlockedDevicesResponse>(
            request("GET", "/api/client/devices/blocked", token = token, body = null),
        ).mapSuccess { it.blocked }

    override suspend fun unblockDevice(token: String, machineId: String): ApiResult<Boolean> =
        decodeSuccess<OkOutcome>(
            request(
                "DELETE",
                "/api/client/devices/blocked/${segment(machineId)}",
                token = token,
                body = null,
            ),
        ).mapSuccess { it.ok }

    private suspend fun postCredentials(
        path: String,
        username: String,
        password: String,
        machineId: String,
    ): ApiResult<SessionPayload> {
        val body = json.encodeToString(CredentialsRequest(username, password, machineId))
        val result = request("POST", path, token = null, body = body)
        return decodeSuccess(result)
    }

    private inline fun <reified T> decodeSuccess(result: ApiResult<String>): ApiResult<T> = when (result) {
        is ApiResult.Failure -> result
        is ApiResult.Success -> try {
            ApiResult.Success(json.decodeFromString<T>(result.value))
        } catch (_: Exception) {
            ApiResult.Failure(ApiErrorKind.PROTOCOL, "中心响应格式异常，请稍后重试")
        }
    }

    private fun decodeRoomList(result: ApiResult<String>): ApiResult<List<RoomInfo>> = when (result) {
        is ApiResult.Failure -> result
        is ApiResult.Success -> try {
            val element = json.parseToJsonElement(result.value)
            val rooms = when {
                element is JsonArray -> json.decodeFromJsonElement<List<RoomInfo>>(element)
                element is JsonObject && element["rooms"] is JsonArray -> {
                    json.decodeFromJsonElement<RoomListResponse>(element).rooms
                }
                else -> null
            }
            if (rooms == null) {
                ApiResult.Failure(ApiErrorKind.PROTOCOL, "中心响应格式异常，请稍后重试")
            } else {
                ApiResult.Success(rooms)
            }
        } catch (_: Exception) {
            ApiResult.Failure(ApiErrorKind.PROTOCOL, "中心响应格式异常，请稍后重试")
        }
    }

    private inline fun <T, R> ApiResult<T>.mapSuccess(transform: (T) -> R): ApiResult<R> = when (this) {
        is ApiResult.Failure -> this
        is ApiResult.Success -> ApiResult.Success(transform(value))
    }

    private suspend fun request(
        method: String,
        path: String,
        token: String?,
        body: String?,
        query: List<Pair<String, String>> = emptyList(),
    ): ApiResult<String> {
        val target = buildPath(path, query)
        return if (method == "PATCH" || (method == "DELETE" && body != null)) {
            rawRequest(method, target, token, body)
        } else {
            connectionRequest(method, target, token, body)
        }
    }

    private suspend fun connectionRequest(
        method: String,
        path: String,
        token: String?,
        body: String?,
    ): ApiResult<String> = withContext(Dispatchers.IO) {
        var connection: HttpURLConnection? = null
        try {
            connection = openConnection(URL(endpoint(baseUrl, path)))
            connection.requestMethod = method
            connection.connectTimeout = CONNECT_TIMEOUT_MS
            connection.readTimeout = READ_TIMEOUT_MS
            connection.useCaches = false
            connection.instanceFollowRedirects = false
            connection.setRequestProperty("Accept", "application/json")
            connection.setRequestProperty("User-Agent", USER_AGENT)
            if (token != null) connection.setRequestProperty("Authorization", "Bearer $token")
            if (body != null) {
                connection.doOutput = true
                connection.setRequestProperty("Content-Type", "application/json; charset=utf-8")
                connection.outputStream.use { output ->
                    output.write(body.toByteArray(Charsets.UTF_8))
                }
            }
            val status = connection.responseCode
            val stream = if (status in 200..299) connection.inputStream else connection.errorStream
            val text = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
            resultFor(status, text)
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            ApiResult.Failure(ApiErrorKind.NETWORK, "无法连接中心服务，请检查网络后重试")
        } finally {
            runCatching { connection?.disconnect() }
        }
    }

    private suspend fun rawRequest(
        method: String,
        path: String,
        token: String?,
        body: String?,
    ): ApiResult<String> = withContext(Dispatchers.IO) {
        var socket: Socket? = null
        val cancellation = currentCoroutineContext()[Job]?.invokeOnCompletion {
            runCatching { socket?.close() }
        }
        try {
            val uri = URI(baseUrl)
            val scheme = uri.scheme.lowercase()
            val host = uri.host
            val port = if (uri.port > 0) uri.port else if (scheme == "https") 443 else 80
            val raw = Socket()
            socket = raw
            raw.connect(InetSocketAddress(host, port), CONNECT_TIMEOUT_MS)
            raw.soTimeout = READ_TIMEOUT_MS
            raw.tcpNoDelay = true
            val active: Socket = if (scheme == "https") {
                val factory = HttpsURLConnection.getDefaultSSLSocketFactory()
                val tls = factory.createSocket(raw, host, port, true) as SSLSocket
                socket = tls
                tls.sslParameters = tls.sslParameters.apply {
                    endpointIdentificationAlgorithm = "HTTPS"
                }
                tls.startHandshake()
                if (!HttpsURLConnection.getDefaultHostnameVerifier().verify(host, tls.session)) {
                    throw SSLPeerUnverifiedException("TLS hostname verification failed")
                }
                tls
            } else {
                raw
            }
            val bodyBytes = body?.toByteArray(Charsets.UTF_8)
            val hostHeader = buildString {
                append(if (host.contains(":")) "[$host]" else host)
                val defaultPort = if (scheme == "https") 443 else 80
                if (port != defaultPort) append(":").append(port)
            }
            val head = buildString {
                append(method).append(' ').append(path).append(" HTTP/1.1\r\n")
                append("Host: ").append(hostHeader).append("\r\n")
                append("Accept: application/json\r\n")
                append("User-Agent: ").append(USER_AGENT).append("\r\n")
                if (token != null) append("Authorization: Bearer ").append(token).append("\r\n")
                if (bodyBytes != null) {
                    append("Content-Type: application/json; charset=utf-8\r\n")
                    append("Content-Length: ").append(bodyBytes.size).append("\r\n")
                }
                append("Connection: close\r\n\r\n")
            }
            val output = active.getOutputStream()
            output.write(head.toByteArray(Charsets.US_ASCII))
            if (bodyBytes != null) output.write(bodyBytes)
            output.flush()
            val input = BufferedInputStream(active.getInputStream())
            val statusLine = readHttpLine(input)
                ?: throw java.io.IOException("缺少 HTTP 状态行")
            val parts = statusLine.split(' ', limit = 3)
            val status = parts.getOrNull(1)?.toIntOrNull()
                ?: throw java.io.IOException("HTTP 状态行格式异常")
            val headers = mutableMapOf<String, String>()
            while (true) {
                val line = readHttpLine(input) ?: break
                if (line.isEmpty()) break
                val colon = line.indexOf(':')
                if (colon > 0) {
                    headers[line.substring(0, colon).trim().lowercase()] =
                        line.substring(colon + 1).trim()
                }
            }
            val responseBytes = readBody(input, headers, status)
            resultFor(status, responseBytes.toString(Charsets.UTF_8))
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            ApiResult.Failure(ApiErrorKind.NETWORK, "无法连接中心服务，请检查网络后重试")
        } finally {
            cancellation?.dispose()
            runCatching { socket?.close() }
        }
    }

    private fun resultFor(status: Int, text: String): ApiResult<String> {
        if (status in 200..299) return ApiResult.Success(text)
        val fallback = fallbackFor(status)
        val safe = Redactor.sanitizeMessage(serverError(text, json), fallback)
        return ApiResult.Failure(kindFor(status), safe, status)
    }

    private fun serverError(text: String, json: Json): String? = runCatching {
        json.parseToJsonElement(text).jsonObject["error"]?.jsonPrimitive?.content
    }.getOrNull()

    private fun buildPath(path: String, query: List<Pair<String, String>>): String {
        val normalized = if (path.startsWith('/')) path else "/$path"
        if (query.isEmpty()) return normalized
        return normalized + "?" + query.joinToString("&") { (key, value) ->
            "${encodeComponent(key)}=${encodeComponent(value)}"
        }
    }

    private fun readBody(input: InputStream, headers: Map<String, String>, status: Int): ByteArray {
        if (status == 204 || status == 304) return ByteArray(0)
        if (headers["transfer-encoding"]?.contains("chunked", ignoreCase = true) == true) {
            return readChunked(input)
        }
        val length = headers["content-length"]?.toLongOrNull()
        if (length != null) {
            if (length > MAX_RESPONSE_BYTES) throw java.io.IOException("响应体过大")
            val output = ByteArray(length.toInt())
            var read = 0
            while (read < output.size) {
                val count = input.read(output, read, output.size - read)
                if (count < 0) break
                read += count
            }
            return if (read == output.size) output else output.copyOf(read)
        }
        val output = ByteArrayOutputStream()
        val buffer = ByteArray(4096)
        while (true) {
            val count = input.read(buffer)
            if (count < 0) break
            if (output.size() + count > MAX_RESPONSE_BYTES) throw java.io.IOException("响应体过大")
            output.write(buffer, 0, count)
        }
        return output.toByteArray()
    }

    private fun readChunked(input: InputStream): ByteArray {
        val output = ByteArrayOutputStream()
        while (true) {
            val line = readHttpLine(input) ?: break
            val size = line.substringBefore(';').trim().toIntOrNull(16)
                ?: throw java.io.IOException("分块响应格式异常")
            if (size == 0) {
                while (true) {
                    val trailer = readHttpLine(input) ?: break
                    if (trailer.isEmpty()) break
                }
                break
            }
            if (output.size() + size > MAX_RESPONSE_BYTES) throw java.io.IOException("响应体过大")
            val chunk = ByteArray(size)
            var read = 0
            while (read < size) {
                val count = input.read(chunk, read, size - read)
                if (count < 0) throw java.io.IOException("分块响应提前结束")
                read += count
            }
            output.write(chunk)
            readHttpLine(input)
        }
        return output.toByteArray()
    }

    private fun readHttpLine(input: InputStream): String? {
        val output = ByteArrayOutputStream()
        while (true) {
            val next = input.read()
            if (next < 0) {
                if (output.size() == 0) return null
                break
            }
            if (next == '\n'.code) break
            if (output.size() < MAX_LINE_BYTES) output.write(next)
        }
        return output.toString(Charsets.ISO_8859_1.name()).removeSuffix("\r")
    }

    companion object {
        private const val CONNECT_TIMEOUT_MS = 10_000
        private const val READ_TIMEOUT_MS = 10_000
        private const val MAX_RESPONSE_BYTES = 4_000_000L
        private const val MAX_LINE_BYTES = 32_768
        private const val USER_AGENT = "BinTierControl-Android/b1.0.0"

        fun endpoint(baseUrl: String, path: String): String =
            baseUrl.trimEnd('/') + "/" + path.trimStart('/')

        internal fun segment(value: String): String =
            URLEncoder.encode(value, Charsets.UTF_8.name()).replace("+", "%20")

        private fun encodeComponent(value: String): String =
            URLEncoder.encode(value, Charsets.UTF_8.name()).replace("+", "%20")

        internal fun kindFor(status: Int): ApiErrorKind = when (status) {
            401 -> ApiErrorKind.UNAUTHORIZED
            403 -> ApiErrorKind.FORBIDDEN
            408 -> ApiErrorKind.NETWORK
            429 -> ApiErrorKind.RATE_LIMITED
            in 400..499 -> ApiErrorKind.REJECTED
            in 500..599 -> ApiErrorKind.SERVER
            else -> ApiErrorKind.PROTOCOL
        }

        internal fun fallbackFor(status: Int): String = when (status) {
            400 -> "请求未通过中心校验，请检查输入后重试"
            401 -> "登录凭据无效或登录会话已失效"
            403 -> "当前账号无权执行此操作"
            408 -> "中心响应超时，请稍后重试"
            429 -> "操作过于频繁，请稍后重试"
            in 500..599 -> "中心服务暂时不可用，请稍后重试"
            else -> "中心拒绝了本次请求"
        }
    }
}
