package dev.bintier.control.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.People
import androidx.compose.material.icons.outlined.PersonAdd
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.bintier.control.AppUiState
import dev.bintier.control.AppViewModel
import dev.bintier.control.data.FriendInfo
import dev.bintier.control.data.FriendRequestInfo
import dev.bintier.control.data.FriendSharedRoom
import dev.bintier.control.data.RoomInfo
import dev.bintier.control.domain.FRIEND_MESSAGE_MAX_CHARS
import dev.bintier.control.domain.isRoomOwner
import dev.bintier.control.domain.safeDisplayText
import dev.bintier.control.domain.validateFriendMessage
import dev.bintier.control.domain.validateFriendUsername
import dev.bintier.control.ui.friendDisplayName
import dev.bintier.control.ui.friendMessageLabel
import dev.bintier.control.ui.formatTimestamp
import dev.bintier.control.ui.roomDisplayName
import dev.bintier.control.ui.roomGroupLabel
import dev.bintier.control.ui.shareAccessLabel
import dev.bintier.control.ui.shareStateLabel
import dev.bintier.control.ui.components.AppCard
import dev.bintier.control.ui.components.AppFormDialog
import dev.bintier.control.ui.components.AppTextField
import dev.bintier.control.ui.components.ConfirmDialog
import dev.bintier.control.ui.components.DangerButton
import dev.bintier.control.ui.components.EmptyStateCard
import dev.bintier.control.ui.components.IconTile
import dev.bintier.control.ui.components.InlineNotice
import dev.bintier.control.ui.components.LoadingStateCard
import dev.bintier.control.ui.components.MetricTile
import dev.bintier.control.ui.components.PageHeader
import dev.bintier.control.ui.components.PillTone
import dev.bintier.control.ui.components.PrimaryButton
import dev.bintier.control.ui.components.ScreenRefreshButton
import dev.bintier.control.ui.components.SecondaryButton
import dev.bintier.control.ui.components.SectionHeader
import dev.bintier.control.ui.components.SelectableOptionRow
import dev.bintier.control.ui.components.StatusPill
import dev.bintier.control.ui.theme.AppTheme

private const val FRIEND_USERNAME_MAX_CHARS = 64

private sealed interface ContactsDialog {
    data object Add : ContactsDialog
    data class ManageShares(val friendUserId: Long) : ContactsDialog
    data class RemoveFriend(val friendUserId: Long) : ContactsDialog
}

@Composable
fun ContactsScreen(
    state: AppUiState,
    viewModel: AppViewModel,
) {
    val colors = AppTheme.colors
    val snapshot = state.friends
    val busy = state.friendsBusyAction != null
    val ownRooms = state.rooms.filter { !it.shared && isRoomOwner(it) }
    var dialog by remember { mutableStateOf<ContactsDialog?>(null) }
    var query by remember { mutableStateOf("") }
    val openDialog: (ContactsDialog) -> Unit = { next ->
        viewModel.clearFriendsFeedback()
        dialog = next
    }

    LaunchedEffect(state.friendsActionResult?.serial) {
        if (dialog != null && state.friendsActionResult != null) {
            dialog = null
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        PageHeader(
            eyebrow = "协作授权",
            title = "联系人",
            subtitle = "管理联系人关系与房间共享权限；共享范围仅限你明确授权的房间。",
            trailing = {
                ScreenRefreshButton(
                    onClick = viewModel::refreshFriends,
                    enabled = !state.friendsLoading,
                    contentDescription = "刷新联系人",
                )
            },
        )

        state.friendsError?.let { message ->
            InlineNotice(
                message = message,
                actionLabel = "重试",
                onAction = viewModel::refreshFriends,
            )
        }
        state.friendsActionError?.let { InlineNotice(message = it) }
        state.friendsActionResult?.let { InlineNotice(message = it.message, error = false) }

        PrimaryButton(
            text = "添加联系人",
            onClick = { openDialog(ContactsDialog.Add) },
            enabled = !busy,
        )

        if (snapshot != null) {
            ContactsSummary(snapshot.friends, snapshot.incoming.size, snapshot.outgoing.size)
            if (snapshot.incoming.isNotEmpty()) {
                IncomingRequestsSection(
                    requests = snapshot.incoming,
                    busy = busy,
                    onAccept = { viewModel.respondFriendRequest(it.requestId, true) },
                    onReject = { viewModel.respondFriendRequest(it.requestId, false) },
                )
            }
            if (snapshot.outgoing.isNotEmpty()) {
                OutgoingRequestsSection(snapshot.outgoing)
            }
            FriendsSection(
                friends = snapshot.friends,
                query = query,
                onQueryChange = {
                    if (it.codePointCount(0, it.length) <= FRIEND_USERNAME_MAX_CHARS) query = it
                },
                busy = busy,
                onManageShares = { openDialog(ContactsDialog.ManageShares(it.userId)) },
                onRemove = { openDialog(ContactsDialog.RemoveFriend(it.userId)) },
                onAdd = { openDialog(ContactsDialog.Add) },
            )
        } else {
            when {
                state.friendsLoading -> LoadingStateCard("正在同步联系人与共享状态")
                state.friendsError != null -> {
                    EmptyStateCard(
                        icon = Icons.Outlined.People,
                        title = "联系人列表暂时不可用",
                        body = "当前无法从中心读取联系人数据，请检查网络后重试。",
                        actionLabel = "重新加载",
                        onAction = viewModel::refreshFriends,
                    )
                }
                else -> LoadingStateCard("等待中心联系人数据")
            }
        }

        Text(
            text = "联系人仅可查看你明确共享的房间；只读共享不显示虚拟 IP、实时流量、成员详情与备注。",
            style = MaterialTheme.typography.bodySmall,
            color = colors.muted,
        )
        Spacer(Modifier.height(6.dp))
    }

    when (val active = dialog) {
        null -> Unit
        ContactsDialog.Add -> AddContactDialog(
            state = state,
            onDismiss = { dialog = null },
            onSend = viewModel::sendFriendRequest,
        )
        is ContactsDialog.ManageShares -> {
            val friend = snapshot?.friends?.firstOrNull { it.userId == active.friendUserId }
            if (friend == null) {
                LaunchedEffect(active.friendUserId) { dialog = null }
            } else {
                ManageSharesDialog(
                    friend = friend,
                    ownRooms = ownRooms,
                    state = state,
                    busy = busy,
                    onDismiss = { dialog = null },
                    onShare = viewModel::shareRoom,
                    onUnshare = viewModel::unshareRoom,
                )
            }
        }
        is ContactsDialog.RemoveFriend -> {
            val friend = snapshot?.friends?.firstOrNull { it.userId == active.friendUserId }
            if (friend == null) {
                LaunchedEffect(active.friendUserId) { dialog = null }
            } else {
                ConfirmDialog(
                    title = "移除联系人",
                    message = "移除联系人「${friendDisplayName(friend.username)}」？相关房间共享会一并撤销，房间所有权不会因此转移。",
                    confirmLabel = "移除联系人",
                    destructive = true,
                    busy = state.friendsBusyAction == "remove-friend",
                    errorMessage = state.friendsActionError,
                    onConfirm = { viewModel.removeFriend(friend.userId) },
                    onDismiss = { dialog = null },
                )
            }
        }
    }
}

@Composable
private fun ContactsSummary(
    friends: List<FriendInfo>,
    incomingCount: Int,
    outgoingCount: Int,
) {
    val metrics = listOf(
        "联系人" to friends.size.toString(),
        "待处理申请" to incomingCount.toString(),
        "共享房间" to friends.sumOf { it.sharedRooms.size }.toString(),
    )
    BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
        val stacked = maxWidth < 360.dp || LocalDensity.current.fontScale > 1.15f
        if (stacked) {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    metrics.take(2).forEach { (label, value) ->
                        MetricTile(label = label, value = value, modifier = Modifier.weight(1f))
                    }
                }
                MetricTile(
                    label = metrics[2].first,
                    value = metrics[2].second,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        } else {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                metrics.forEach { (label, value) ->
                    MetricTile(label = label, value = value, modifier = Modifier.weight(1f))
                }
            }
        }
    }
    if (outgoingCount > 0) {
        Text(
            text = "另有 $outgoingCount 条已发送申请等待对方处理。",
            style = MaterialTheme.typography.bodySmall,
            color = AppTheme.colors.textSecondary,
        )
    }
}

@Composable
private fun IncomingRequestsSection(
    requests: List<FriendRequestInfo>,
    busy: Boolean,
    onAccept: (FriendRequestInfo) -> Unit,
    onReject: (FriendRequestInfo) -> Unit,
) {
    val colors = AppTheme.colors
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SectionHeader(
            title = "待处理申请",
            subtitle = "接受后双方建立联系人关系；申请详情不展示内部账号标识。",
        )
        requests.forEach { request ->
            AppCard {
                Row(
                    verticalAlignment = Alignment.Top,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    IconTile(icon = Icons.Outlined.PersonAdd, size = 44.dp)
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Text(
                            text = "新的联系人申请",
                            style = MaterialTheme.typography.labelMedium,
                            color = colors.primaryStrong,
                        )
                        Text(
                            text = friendDisplayName(request.username),
                            style = MaterialTheme.typography.titleMedium,
                            color = colors.textPrimary,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = friendMessageLabel(request.message),
                            style = MaterialTheme.typography.bodyMedium,
                            color = colors.textSecondary,
                        )
                        formatTimestamp(request.createdAt).takeIf { it.isNotBlank() }?.let { time ->
                            Text(
                                text = "申请时间 $time",
                                style = MaterialTheme.typography.bodySmall,
                                color = colors.muted,
                            )
                        }
                    }
                }
                Spacer(Modifier.height(12.dp))
                BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
                    val stacked = maxWidth < 300.dp || LocalDensity.current.fontScale > 1.15f
                    if (stacked) {
                        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            PrimaryButton(
                                text = "接受申请",
                                onClick = { onAccept(request) },
                                enabled = !busy,
                            )
                            SecondaryButton(
                                text = "拒绝申请",
                                onClick = { onReject(request) },
                                enabled = !busy,
                            )
                        }
                    } else {
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            SecondaryButton(
                                text = "拒绝申请",
                                onClick = { onReject(request) },
                                enabled = !busy,
                                modifier = Modifier.weight(1f),
                            )
                            PrimaryButton(
                                text = "接受申请",
                                onClick = { onAccept(request) },
                                enabled = !busy,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun OutgoingRequestsSection(requests: List<FriendRequestInfo>) {
    val colors = AppTheme.colors
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SectionHeader(
            title = "已发送的申请",
            subtitle = "共 ${requests.size} 条，等待对方处理。",
        )
        requests.forEach { request ->
            AppCard(contentPadding = androidx.compose.foundation.layout.PaddingValues(14.dp)) {
                Row(
                    verticalAlignment = Alignment.Top,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    IconTile(icon = Icons.Outlined.PersonAdd, size = 40.dp)
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(5.dp),
                    ) {
                        Text(
                            text = friendDisplayName(request.username),
                            style = MaterialTheme.typography.titleSmall,
                            color = colors.textPrimary,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = friendMessageLabel(request.message),
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.textSecondary,
                        )
                        StatusPill("等待对方处理", PillTone.WARN)
                    }
                }
            }
        }
    }
}

@Composable
private fun FriendsSection(
    friends: List<FriendInfo>,
    query: String,
    onQueryChange: (String) -> Unit,
    busy: Boolean,
    onManageShares: (FriendInfo) -> Unit,
    onRemove: (FriendInfo) -> Unit,
    onAdd: () -> Unit,
) {
    val colors = AppTheme.colors
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        SectionHeader(
            title = "联系人列表",
            subtitle = "共 ${friends.size} 位联系人；共享权限可随时调整或撤销。",
        )
        if (friends.isEmpty()) {
            EmptyStateCard(
                icon = Icons.Outlined.People,
                title = "暂无联系人",
                body = "输入对方的中心账号名称发送联系人申请，对方接受后会出现在这里。",
                actionLabel = "添加联系人",
                onAction = onAdd,
            )
            return@Column
        }
        AppTextField(
            value = query,
            onValueChange = onQueryChange,
            label = "搜索联系人",
            placeholder = "按联系人名称筛选",
            leadingIcon = Icons.Outlined.Search,
            singleLine = true,
        )
        val normalized = query.trim()
        val visible = if (normalized.isEmpty()) {
            friends
        } else {
            friends.filter { friend ->
                friendDisplayName(friend.username).contains(normalized, ignoreCase = true)
            }
        }
        if (visible.isEmpty()) {
            InlineNotice(message = "未找到匹配的联系人，请调整搜索条件。", error = false)
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                visible.forEach { friend ->
                    FriendCard(
                        friend = friend,
                        busy = busy,
                        onManageShares = { onManageShares(friend) },
                        onRemove = { onRemove(friend) },
                    )
                }
            }
        }
        Text(
            text = "联系人功能仅用于好友关系与房间共享，不包含聊天、文件传输或手动服务器入口。",
            style = MaterialTheme.typography.bodySmall,
            color = colors.muted,
        )
    }
}

@Composable
private fun FriendCard(
    friend: FriendInfo,
    busy: Boolean,
    onManageShares: () -> Unit,
    onRemove: () -> Unit,
) {
    val colors = AppTheme.colors
    val name = friendDisplayName(friend.username)
    AppCard {
        Row(
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(13.dp),
        ) {
            IconTile(icon = Icons.Outlined.People, size = 46.dp)
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(7.dp),
            ) {
                Text(
                    text = name,
                    style = MaterialTheme.typography.titleLarge,
                    color = colors.textPrimary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    StatusPill(
                        text = if (friend.online) "在线" else "离线",
                        tone = if (friend.online) PillTone.PRIMARY else PillTone.NEUTRAL,
                    )
                    StatusPill(
                        text = "${friend.deviceCount} 台设备",
                        tone = PillTone.NEUTRAL,
                    )
                }
            }
        }

        Spacer(Modifier.height(12.dp))
        if (friend.sharedRooms.isEmpty()) {
            Text(
                text = "尚未向该联系人共享房间。",
                style = MaterialTheme.typography.bodyMedium,
                color = colors.textSecondary,
            )
        } else {
            Text(
                text = "已授权共享",
                style = MaterialTheme.typography.titleSmall,
                color = colors.textPrimary,
            )
            Spacer(Modifier.height(8.dp))
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                friend.sharedRooms.forEach { room ->
                    SharedRoomSummary(room)
                }
            }
        }

        Spacer(Modifier.height(14.dp))
        BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
            val stacked = maxWidth < 320.dp || LocalDensity.current.fontScale > 1.15f
            if (stacked) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    SecondaryButton(
                        text = "管理共享",
                        onClick = onManageShares,
                        enabled = !busy,
                        icon = Icons.Outlined.Share,
                    )
                    DangerButton(
                        text = "移除联系人",
                        onClick = onRemove,
                        enabled = !busy,
                    )
                }
            } else {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    SecondaryButton(
                        text = "管理共享",
                        onClick = onManageShares,
                        enabled = !busy,
                        icon = Icons.Outlined.Share,
                        modifier = Modifier.weight(1f),
                    )
                    DangerButton(
                        text = "移除联系人",
                        onClick = onRemove,
                        enabled = !busy,
                        modifier = Modifier.weight(1f),
                    )
                }
            }
        }
    }
}

@Composable
private fun SharedRoomSummary(room: FriendSharedRoom) {
    val colors = AppTheme.colors
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(14.dp),
        color = colors.surfaceSoft,
        border = BorderStroke(1.dp, colors.line),
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            Text(
                text = safeDisplayText(room.displayName, "未命名房间"),
                style = MaterialTheme.typography.titleSmall,
                color = colors.textPrimary,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = "${shareAccessLabel(room.access)} · ${shareStateLabel(room.state)}",
                style = MaterialTheme.typography.bodySmall,
                color = colors.textSecondary,
            )
        }
    }
}

@Composable
private fun AddContactDialog(
    state: AppUiState,
    onDismiss: () -> Unit,
    onSend: (String, String) -> Unit,
) {
    var username by remember { mutableStateOf("") }
    var message by remember { mutableStateOf("") }
    val busy = state.friendsBusyAction == "add-friend"
    val usernameError = if (username.isNotEmpty()) validateFriendUsername(username) else null
    val messageError = if (message.isNotEmpty()) validateFriendMessage(message) else null
    val canSubmit = username.codePointCount(0, username.length) in 1..FRIEND_USERNAME_MAX_CHARS &&
        validateFriendUsername(username) == null &&
        validateFriendMessage(message) == null

    AppFormDialog(
        title = "添加联系人",
        subtitle = "输入对方的中心账号名称发送申请；不提供聊天或文件传输。",
        onDismiss = onDismiss,
        confirmLabel = "发送申请",
        onConfirm = { onSend(username, message) },
        busy = busy,
        confirmEnabled = canSubmit,
        content = {
            AppTextField(
                value = username,
                onValueChange = {
                    if (it.codePointCount(0, it.length) <= FRIEND_USERNAME_MAX_CHARS) username = it
                },
                label = "中心账号名称",
                placeholder = "输入对方的账号名称",
                supportingText = "${username.codePointCount(0, username.length)}/$FRIEND_USERNAME_MAX_CHARS",
                error = usernameError,
                enabled = !busy,
            )
            AppTextField(
                value = message,
                onValueChange = {
                    if (it.codePointCount(0, it.length) <= FRIEND_MESSAGE_MAX_CHARS) message = it
                },
                label = "验证留言（可选）",
                placeholder = "简要说明添加原因",
                supportingText = "${message.codePointCount(0, message.length)}/$FRIEND_MESSAGE_MAX_CHARS",
                error = messageError,
                enabled = !busy,
                singleLine = false,
                minLines = 2,
                maxLines = 3,
            )
            InlineNotice(
                message = "对方接受后，双方才会出现在联系人列表；申请不会自动授予任何房间权限。",
                error = false,
            )
            state.friendsActionError?.let { InlineNotice(message = it) }
        },
    )
}

@Composable
private fun ManageSharesDialog(
    friend: FriendInfo,
    ownRooms: List<RoomInfo>,
    state: AppUiState,
    busy: Boolean,
    onDismiss: () -> Unit,
    onShare: (String, Long, String) -> Unit,
    onUnshare: (String, Long) -> Unit,
) {
    val colors = AppTheme.colors
    var selectedRoomId by remember(friend.userId) { mutableStateOf("") }
    var access by remember(friend.userId) { mutableStateOf("connect") }
    val availableRooms = ownRooms.filter { room ->
        friend.sharedRooms.none { it.networkId == room.networkId }
    }
    val chosen = availableRooms.firstOrNull { it.networkId == selectedRoomId }
        ?: availableRooms.firstOrNull()

    AppFormDialog(
        title = "房间共享",
        subtitle = "为「${friendDisplayName(friend.username)}」管理可查看或可加入的房间。",
        onDismiss = onDismiss,
        confirmLabel = "共享房间",
        onConfirm = {
            chosen?.let { onShare(it.networkId, friend.userId, access) }
        },
        busy = busy,
        confirmEnabled = chosen != null && friend.deviceCount > 0 && !busy,
        content = {
            if (friend.sharedRooms.isNotEmpty()) {
                Text(
                    text = "已共享房间",
                    style = MaterialTheme.typography.titleSmall,
                    color = colors.textPrimary,
                )
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    friend.sharedRooms.forEach { room ->
                        ManagedSharedRoomRow(
                            room = room,
                            busy = busy,
                            onToggleAccess = {
                                val nextAccess = if (room.access == "view") "connect" else "view"
                                onShare(room.networkId, friend.userId, nextAccess)
                            },
                            onUnshare = { onUnshare(room.networkId, friend.userId) },
                        )
                    }
                }
            } else {
                InlineNotice(
                    message = "尚未向该联系人共享房间。",
                    error = false,
                )
            }

            if (ownRooms.isEmpty()) {
                InlineNotice(
                    message = "当前账号暂无可共享的房间。",
                    error = false,
                )
            } else if (availableRooms.isEmpty()) {
                InlineNotice(
                    message = "所有可管理房间均已共享给该联系人。",
                    error = false,
                )
            } else {
                Text(
                    text = "新增共享",
                    style = MaterialTheme.typography.titleSmall,
                    color = colors.textPrimary,
                )
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    availableRooms.forEach { room ->
                        SelectableOptionRow(
                            selected = chosen?.networkId == room.networkId,
                            onClick = { selectedRoomId = room.networkId },
                            title = roomDisplayName(room),
                            subtitle = room.serverGroup?.let { roomGroupLabel(it) } ?: "中心托管房间",
                            enabled = !busy,
                            leadingIcon = Icons.Outlined.Share,
                        )
                    }
                }
                Text(
                    text = "访问权限",
                    style = MaterialTheme.typography.titleSmall,
                    color = colors.textPrimary,
                )
                SelectableOptionRow(
                    selected = access == "connect",
                    onClick = { access = "connect" },
                    title = "可加入组网",
                    subtitle = "对方可在房间列表中查看并加入该房间。",
                    enabled = !busy,
                    leadingIcon = Icons.Outlined.Share,
                )
                SelectableOptionRow(
                    selected = access == "view",
                    onClick = { access = "view" },
                    title = "只读共享",
                    subtitle = "仅展示房间名称与授权状态，不显示虚拟 IP、成员详情与备注。",
                    enabled = !busy,
                    leadingIcon = Icons.Outlined.Lock,
                )
            }

            if (friend.deviceCount <= 0L) {
                InlineNotice(
                    message = "对方尚未登记设备，暂时不能接受房间共享；请对方先连接中心。",
                    error = false,
                )
            }
            state.friendsActionError?.let { InlineNotice(message = it) }
        },
    )
}

@Composable
private fun ManagedSharedRoomRow(
    room: FriendSharedRoom,
    busy: Boolean,
    onToggleAccess: () -> Unit,
    onUnshare: () -> Unit,
) {
    val colors = AppTheme.colors
    val nextAccess = if (room.access == "view") "connect" else "view"
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(16.dp),
        color = colors.surfaceSoft,
        border = BorderStroke(1.dp, colors.line),
    ) {
        Column(
            modifier = Modifier.padding(start = 12.dp, top = 10.dp, end = 8.dp, bottom = 4.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = safeDisplayText(room.displayName, "未命名房间"),
                style = MaterialTheme.typography.titleSmall,
                color = colors.textPrimary,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = "${shareAccessLabel(room.access)} · ${shareStateLabel(room.state)}",
                style = MaterialTheme.typography.bodySmall,
                color = colors.textSecondary,
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(
                    onClick = onToggleAccess,
                    enabled = !busy,
                    modifier = Modifier.heightIn(min = 48.dp),
                ) {
                    Text(
                        text = if (nextAccess == "connect") "允许加入" else "设为只读",
                        fontWeight = MaterialTheme.typography.labelLarge.fontWeight,
                    )
                }
                TextButton(
                    onClick = onUnshare,
                    enabled = !busy,
                    modifier = Modifier.heightIn(min = 48.dp),
                ) {
                    Text(
                        text = "撤销共享",
                        color = if (busy) colors.muted else colors.danger,
                        fontWeight = MaterialTheme.typography.labelLarge.fontWeight,
                    )
                }
            }
        }
    }
}
