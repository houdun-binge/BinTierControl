package dev.bintier.control.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.ConfirmationNumber
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.MeetingRoom
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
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
import dev.bintier.control.data.RoomInfo
import dev.bintier.control.data.ServerGroup
import dev.bintier.control.domain.ROOM_NAME_MAX_CHARS
import dev.bintier.control.domain.isPendingShareRequest
import dev.bintier.control.domain.isReadOnlySharedRoom
import dev.bintier.control.domain.isRoomOwner
import dev.bintier.control.domain.safeDisplayText
import dev.bintier.control.domain.validateInviteCode
import dev.bintier.control.domain.validateRoomName
import dev.bintier.control.ui.components.AppCard
import dev.bintier.control.ui.components.AppFormDialog
import dev.bintier.control.ui.components.AppTextField
import dev.bintier.control.ui.components.EmptyStateCard
import dev.bintier.control.ui.components.IconTile
import dev.bintier.control.ui.components.InlineNotice
import dev.bintier.control.ui.components.KeyValueRow
import dev.bintier.control.ui.components.LoadingStateCard
import dev.bintier.control.ui.components.MetricTile
import dev.bintier.control.ui.components.PageHeader
import dev.bintier.control.ui.components.PillTone
import dev.bintier.control.ui.components.PrimaryButton
import dev.bintier.control.ui.components.ScreenRefreshButton
import dev.bintier.control.ui.components.SecondaryButton
import dev.bintier.control.ui.components.SelectableOptionRow
import dev.bintier.control.ui.components.StatusPill
import dev.bintier.control.ui.roomDisplayName
import dev.bintier.control.ui.roomGroupLabel
import dev.bintier.control.ui.roomOwnerLine
import dev.bintier.control.ui.roomStatusLabel
import dev.bintier.control.ui.theme.AppTheme

@Composable
fun RoomsScreen(
    state: AppUiState,
    viewModel: AppViewModel,
) {
    var showCreate by remember { mutableStateOf(false) }
    var showRedeem by remember { mutableStateOf(false) }
    val colors = AppTheme.colors
    val busy = state.roomBusyAction != null

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        PageHeader(
            eyebrow = "中心房间",
            title = "房间",
            subtitle = "创建房间、兑换邀请码并管理成员关系；进入房间详情并完成授权后开始组网。",
            trailing = {
                ScreenRefreshButton(
                    onClick = viewModel::refreshRooms,
                    enabled = !state.roomsLoading,
                    contentDescription = "刷新房间",
                )
            },
        )

        state.roomsError?.let { message ->
            InlineNotice(
                message = message,
                actionLabel = "重试",
                onAction = viewModel::refreshRooms,
            )
        }
        state.roomActionError?.let { InlineNotice(message = it) }
        state.roomActionResult?.let { InlineNotice(message = it.message, error = false) }

        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            PrimaryButton(
                text = "创建房间",
                onClick = {
                    viewModel.clearRoomFeedback()
                    showCreate = true
                },
                enabled = !busy,
            )
            SecondaryButton(
                text = "兑换邀请码",
                onClick = {
                    viewModel.clearRoomFeedback()
                    showRedeem = true
                },
                enabled = !busy,
                icon = Icons.Outlined.ConfirmationNumber,
            )
        }

        if (state.roomsLoaded) {
            RoomsSummary(state)
        }

        when {
            state.roomsLoading && state.rooms.isEmpty() -> LoadingStateCard("正在同步房间与成员状态")
            state.rooms.isEmpty() && state.roomsError != null && !state.roomsLoading -> {
                EmptyStateCard(
                    icon = Icons.Outlined.MeetingRoom,
                    title = "房间列表暂时不可用",
                    body = "当前无法从中心读取房间数据，请检查网络后重试。",
                    actionLabel = "重新加载",
                    onAction = viewModel::refreshRooms,
                )
            }
            state.rooms.isEmpty() && state.roomsLoaded -> {
                EmptyStateCard(
                    icon = Icons.Outlined.MeetingRoom,
                    title = "暂无房间",
                    body = "创建一个房间，或输入房主提供的邀请码加入已有房间。",
                    actionLabel = "创建房间",
                    onAction = {
                        viewModel.clearRoomFeedback()
                        showCreate = true
                    },
                )
            }
            state.rooms.isNotEmpty() -> {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    state.rooms.forEach { room ->
                        RoomCard(
                            room = room,
                            busy = busy,
                            onOpen = { viewModel.selectRoom(room.networkId) },
                            onJoin = { viewModel.joinRoom(room.networkId) },
                            onLeave = { viewModel.leaveRoom(room.networkId) },
                        )
                    }
                }
            }
            !state.roomsLoading -> LoadingStateCard("等待中心房间数据")
        }

        Text(
            text = "待确认申请不计入房间成员数；只读共享不显示虚拟 IP、成员详情与备注。",
            style = MaterialTheme.typography.bodySmall,
            color = colors.muted,
        )
        Spacer(Modifier.height(6.dp))
    }

    if (showCreate) {
        CreateRoomDialog(
            state = state,
            onDismiss = { showCreate = false },
            onCreate = viewModel::createRoom,
        )
    }
    if (showRedeem) {
        RedeemInviteDialog(
            state = state,
            onDismiss = { showRedeem = false },
            onRedeem = viewModel::redeemInvite,
        )
    }
}

@Composable
private fun RoomsSummary(state: AppUiState) {
    val joined = state.rooms.count { it.joined && !isPendingShareRequest(it) && !isReadOnlySharedRoom(it) }
    val pending = state.rooms.sumOf { it.pendingRequestCount }
    val metrics = listOf(
        "房间总数" to state.rooms.size.toString(),
        "已加入" to joined.toString(),
        "待确认申请" to pending.toString(),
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
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    MetricTile(label = metrics[2].first, value = metrics[2].second, modifier = Modifier.weight(1f))
                    Spacer(Modifier.weight(1f))
                }
            }
        } else {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                metrics.forEach { (label, value) ->
                    MetricTile(label = label, value = value, modifier = Modifier.weight(1f))
                }
            }
        }
    }
}

@Composable
private fun RoomCard(
    room: RoomInfo,
    busy: Boolean,
    onOpen: () -> Unit,
    onJoin: () -> Unit,
    onLeave: () -> Unit,
) {
    val colors = AppTheme.colors
    val pending = isPendingShareRequest(room)
    val readOnly = isReadOnlySharedRoom(room)
    val owner = isRoomOwner(room)
    val name = roomDisplayName(room)
    val status = roomStatusLabel(room)
    val badges = buildList {
        add(
            status to when {
                pending -> PillTone.WARN
                readOnly -> PillTone.NEUTRAL
                room.joined -> PillTone.PRIMARY
                else -> PillTone.NEUTRAL
            },
        )
        if (owner && !room.shared) add("房主" to PillTone.PRIMARY)
        if (room.shared && !pending && !readOnly) {
            add((if (room.invited) "邀请加入" else "联系人共享") to PillTone.PRIMARY)
        }
        if (!room.shared && room.pendingRequestCount > 0) {
            add("${room.pendingRequestCount} 个申请待确认" to PillTone.WARN)
        }
        if (!room.shared && room.syncFailedCount > 0) {
            add("${room.syncFailedCount} 台同步失败" to PillTone.DANGER)
        }
    }

    AppCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(13.dp),
        ) {
            IconTile(
                icon = if (pending || readOnly) Icons.Outlined.Lock else Icons.Outlined.MeetingRoom,
                size = 46.dp,
            )
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = name,
                    style = MaterialTheme.typography.titleLarge,
                    color = colors.textPrimary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    badges.chunked(2).forEach { rowBadges ->
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            rowBadges.forEach { (label, tone) -> StatusPill(label, tone) }
                        }
                    }
                }
                Text(
                    text = roomOwnerLine(room),
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.textSecondary,
                )
            }
        }

        Spacer(Modifier.height(12.dp))
        room.serverGroup?.let { group ->
            KeyValueRow("服务器组", roomGroupLabel(group))
            Spacer(Modifier.height(8.dp))
        }
        if (!pending && !readOnly) {
            room.virtualCidr?.takeIf { it.isNotBlank() }?.let {
                KeyValueRow("虚拟网段", it)
                Spacer(Modifier.height(8.dp))
            }
            KeyValueRow(
                "中心成员",
                "${room.memberCount} 人 · 在线 ${room.onlineMemberCount} 人",
            )
        }

        if (pending) {
            Spacer(Modifier.height(12.dp))
            InlineNotice(
                message = "加入申请待房主确认；确认前不分配配置，也不计入房间成员数。",
                error = false,
            )
        } else if (readOnly) {
            Spacer(Modifier.height(12.dp))
            InlineNotice(
                message = "只读共享：不显示虚拟 IP、成员详情与备注，也不能加入组网。",
                error = false,
            )
        }

        Spacer(Modifier.height(14.dp))
        BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
            val stacked = maxWidth < 300.dp || LocalDensity.current.fontScale > 1.15f
            when {
                pending -> {
                    SecondaryButton(
                        text = "撤回申请",
                        onClick = onLeave,
                        enabled = !busy,
                    )
                }
                stacked -> {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        SecondaryButton(
                            text = if (readOnly) "查看信息" else "查看详情",
                            onClick = onOpen,
                            enabled = !busy,
                        )
                        if (!room.shared && !room.joined) {
                            PrimaryButton(
                                text = "加入房间",
                                onClick = onJoin,
                                enabled = !busy,
                            )
                        }
                    }
                }
                else -> {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        SecondaryButton(
                            text = if (readOnly) "查看信息" else "查看详情",
                            onClick = onOpen,
                            enabled = !busy,
                            modifier = Modifier.weight(1f),
                        )
                        if (!room.shared && !room.joined) {
                            PrimaryButton(
                                text = "加入房间",
                                onClick = onJoin,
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
private fun CreateRoomDialog(
    state: AppUiState,
    onDismiss: () -> Unit,
    onCreate: (String, String) -> Unit,
) {
    var name by remember { mutableStateOf("") }
    var selectedGroupId by remember { mutableStateOf("") }
    var submitted by remember { mutableStateOf(false) }
    val busy = state.roomBusyAction == "create-room"
    val groups = state.profile?.serverGroups.orEmpty()
        .filter { it.available && it.enabledNodeCount > 0 }
    val chosen = groups.firstOrNull { it.groupId == selectedGroupId } ?: groups.firstOrNull()
    val nameError = if (name.isNotEmpty()) validateRoomName(name) else null
    val charCount = name.codePointCount(0, name.length)

    LaunchedEffect(state.roomActionResult?.serial) {
        if (submitted && state.roomActionResult != null) onDismiss()
    }

    AppFormDialog(
        title = "创建房间",
        subtitle = "服务器组由中心下发，节点端点与网络密钥不会出现在客户端。",
        onDismiss = onDismiss,
        confirmLabel = "创建房间",
        onConfirm = {
            val group = chosen ?: return@AppFormDialog
            submitted = true
            onCreate(name, group.groupId)
        },
        busy = busy,
        confirmEnabled = chosen != null && validateRoomName(name) == null,
        content = {
            AppTextField(
                value = name,
                onValueChange = {
                    if (it.codePointCount(0, it.length) <= ROOM_NAME_MAX_CHARS) name = it
                },
                label = "房间名称",
                placeholder = "例如：研发协作室",
                supportingText = "$charCount/$ROOM_NAME_MAX_CHARS",
                error = nameError,
                enabled = !busy,
            )
            Text(
                text = "选择服务器组",
                style = MaterialTheme.typography.titleSmall,
                color = AppTheme.colors.textPrimary,
            )
            if (groups.isEmpty()) {
                InlineNotice(
                    message = "当前账号暂无可用服务器组，请联系中心管理员授权。",
                    error = false,
                )
            } else {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    groups.forEach { group ->
                        ServerGroupOption(
                            group = group,
                            selected = chosen?.groupId == group.groupId,
                            enabled = !busy,
                            onClick = { selectedGroupId = group.groupId },
                        )
                    }
                }
            }
            state.roomActionError?.let { InlineNotice(message = it) }
            Text(
                text = "创建后仅建立中心成员关系；进入房间详情并授予系统 VPN 权限后开始连接组网。",
                style = MaterialTheme.typography.bodySmall,
                color = AppTheme.colors.textSecondary,
            )
        },
    )
}

@Composable
private fun ServerGroupOption(
    group: ServerGroup,
    selected: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val name = safeDisplayText(group.name, "未命名服务器组")
    val description = safeDisplayText(group.description, "未提供说明")
    SelectableOptionRow(
        selected = selected,
        onClick = onClick,
        title = "$name · ${group.enabledNodeCount} 个可用节点",
        subtitle = description,
        enabled = enabled,
        leadingIcon = Icons.Outlined.MeetingRoom,
    )
}

@Composable
private fun RedeemInviteDialog(
    state: AppUiState,
    onDismiss: () -> Unit,
    onRedeem: (String) -> Unit,
) {
    var code by remember { mutableStateOf("") }
    var submitted by remember { mutableStateOf(false) }
    val busy = state.roomBusyAction == "redeem-invite"
    val codeError = if (code.isNotEmpty()) validateInviteCode(code) else null

    LaunchedEffect(state.roomActionResult?.serial) {
        if (submitted && state.roomActionResult != null) onDismiss()
    }

    AppFormDialog(
        title = "兑换邀请码",
        subtitle = "邀请码用于加入房主指定的房间，不在本地保存。",
        onDismiss = onDismiss,
        confirmLabel = "兑换并加入",
        onConfirm = {
            submitted = true
            onRedeem(code)
        },
        busy = busy,
        confirmEnabled = validateInviteCode(code) == null,
        content = {
            AppTextField(
                value = code,
                onValueChange = { code = it },
                label = "邀请码",
                placeholder = "输入房主提供的邀请码",
                error = codeError,
                enabled = !busy,
                leadingIcon = Icons.Outlined.ConfirmationNumber,
            )
            InlineNotice(
                message = "需要审批的邀请在房主确认前不会下发配置，也不计入房间成员数。",
                error = false,
            )
            state.roomActionError?.let { InlineNotice(message = it) }
        },
    )
}
