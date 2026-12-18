package dev.bintier.control.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.Key
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.MeetingRoom
import androidx.compose.material.icons.outlined.PersonAdd
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material.icons.outlined.Sync
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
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
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.bintier.control.ActionFeedback
import dev.bintier.control.AppUiState
import dev.bintier.control.AppViewModel
import dev.bintier.control.data.RoomInfo
import dev.bintier.control.data.RoomInviteInfo
import dev.bintier.control.data.RoomMemberInfo
import dev.bintier.control.domain.MEMBER_NOTE_MAX_CHARS
import dev.bintier.control.domain.canConnectRoom
import dev.bintier.control.domain.canEditMember
import dev.bintier.control.domain.canRemoveRoomMember
import dev.bintier.control.domain.canShowMemberDetails
import dev.bintier.control.domain.isPendingRequestMember
import dev.bintier.control.domain.isPendingShareRequest
import dev.bintier.control.domain.isReadOnlyShareMember
import dev.bintier.control.domain.isReadOnlySharedRoom
import dev.bintier.control.domain.isRoomOwner
import dev.bintier.control.domain.pendingMembers
import dev.bintier.control.domain.safeDisplayText
import dev.bintier.control.domain.validateFixedIpv4
import dev.bintier.control.domain.validateInviteHours
import dev.bintier.control.domain.validateInviteMaxUses
import dev.bintier.control.domain.validateMemberNote
import dev.bintier.control.domain.validateRoomName
import dev.bintier.control.domain.visibleMembers
import dev.bintier.control.network.TunnelPhase
import dev.bintier.control.network.TunnelUiState
import dev.bintier.control.ui.formatTimestamp
import dev.bintier.control.ui.deviceOsLabel
import dev.bintier.control.ui.inviteStatusLabel
import dev.bintier.control.ui.inviteTimeLabel
import dev.bintier.control.ui.inviteUseDeviceName
import dev.bintier.control.ui.inviteUseDisplayName
import dev.bintier.control.ui.inviteUseShareStateLabel
import dev.bintier.control.ui.inviteUseStatusLabel
import dev.bintier.control.ui.memberAddressLabel
import dev.bintier.control.ui.memberKindLabel
import dev.bintier.control.ui.memberLastSeenLabel
import dev.bintier.control.ui.memberName
import dev.bintier.control.ui.memberNoteLabel
import dev.bintier.control.ui.roomDisplayName
import dev.bintier.control.ui.roomGroupLabel
import dev.bintier.control.ui.roomOwnerLine
import dev.bintier.control.ui.roomStatusLabel
import dev.bintier.control.ui.tunnelIsActive
import dev.bintier.control.ui.tunnelStatusDescription
import dev.bintier.control.ui.tunnelStatusLabel
import dev.bintier.control.ui.components.AppCard
import dev.bintier.control.ui.components.AppFormDialog
import dev.bintier.control.ui.components.AppTextField
import dev.bintier.control.ui.components.ConfirmDialog
import dev.bintier.control.ui.components.DangerButton
import dev.bintier.control.ui.components.IconTile
import dev.bintier.control.ui.components.InlineNotice
import dev.bintier.control.ui.components.KeyValueRow
import dev.bintier.control.ui.components.LoadingStateCard
import dev.bintier.control.ui.components.PillTone
import dev.bintier.control.ui.components.PrimaryButton
import dev.bintier.control.ui.components.ScreenRefreshButton
import dev.bintier.control.ui.components.SecondaryButton
import dev.bintier.control.ui.components.SectionHeader
import dev.bintier.control.ui.components.StatusPill
import dev.bintier.control.ui.theme.AppTheme

private sealed interface RoomDetailDialog {
    data object Rename : RoomDetailDialog
    data object Delete : RoomDetailDialog
    data object RotateSecret : RoomDetailDialog
    data object CreateInvite : RoomDetailDialog
    data object LeaveRoom : RoomDetailDialog
    data class EditMember(val member: RoomMemberInfo) : RoomDetailDialog
    data class RemoveMember(val member: RoomMemberInfo) : RoomDetailDialog
    data class RevokeInvite(val invite: RoomInviteInfo) : RoomDetailDialog
    data class RejectShare(val shareId: String) : RoomDetailDialog
}

@Composable
fun RoomDetailScreen(
    state: AppUiState,
    viewModel: AppViewModel,
) {
    val colors = AppTheme.colors
    val room = state.rooms.firstOrNull { it.networkId == state.selectedRoomId }
    var dialog by remember { mutableStateOf<RoomDetailDialog?>(null) }
    val openDialog: (RoomDetailDialog) -> Unit = { next ->
        viewModel.clearRoomFeedback()
        dialog = next
    }
    val busy = state.roomBusyAction != null

    if (room == null) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            DetailHeader(
                title = "房间详情",
                subtitle = "当前房间信息不可用",
                onBack = viewModel::closeRoomDetail,
                onRefresh = viewModel::refreshSelectedRoom,
                refreshEnabled = false,
            )
            InlineNotice(message = "当前房间已不可用或已被删除。")
            SecondaryButton("返回房间列表", onClick = viewModel::closeRoomDetail)
        }
        return
    }

    val pending = isPendingShareRequest(room)
    val readOnly = isReadOnlySharedRoom(room)
    val owner = isRoomOwner(room) && !room.shared

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        DetailHeader(
            title = roomDisplayName(room),
            subtitle = roomOwnerLine(room),
            onBack = viewModel::closeRoomDetail,
            onRefresh = viewModel::refreshSelectedRoom,
            refreshEnabled = !state.roomsLoading,
        )

        state.roomActionError?.let { InlineNotice(message = it) }
        state.roomActionResult?.let { InlineNotice(message = it.message, error = false) }

        RoomOverviewCard(
            room = room,
            owner = owner,
            pending = pending,
            readOnly = readOnly,
            busy = busy,
            onJoin = { viewModel.joinRoom(room.networkId) },
            onLeave = { openDialog(RoomDetailDialog.LeaveRoom) },
        )

        if (canConnectRoom(room)) {
            RoomNetworkCard(
                network = state.network,
                networkActionError = state.networkActionError,
                busy = busy,
                onEnter = { viewModel.requestEnterRoom(room.networkId) },
                onDisconnect = viewModel::disconnectNetwork,
                onClearFeedback = viewModel::clearNetworkFeedback,
            )
        }

        if (!pending && !readOnly) {
            if (owner || room.joined) {
                RoomManagementCard(
                    room = room,
                    owner = owner,
                    busy = busy,
                    onRename = { openDialog(RoomDetailDialog.Rename) },
                    onRotateSecret = { openDialog(RoomDetailDialog.RotateSecret) },
                    onResync = { viewModel.resyncRoomShares(room.networkId) },
                    onDelete = { openDialog(RoomDetailDialog.Delete) },
                )
            }

            MembersSection(
                state = state,
                room = room,
                busy = busy,
                onRetry = viewModel::refreshSelectedRoom,
                onEdit = { openDialog(RoomDetailDialog.EditMember(it)) },
                onRemove = { openDialog(RoomDetailDialog.RemoveMember(it)) },
                onRejectShare = { openDialog(RoomDetailDialog.RejectShare(it)) },
                onApproveShare = { viewModel.approveRoomShare(room.networkId, it) },
                onRejectShareAction = { viewModel.rejectRoomShare(room.networkId, it) },
            )

            if (owner) {
                InvitesSection(
                    state = state,
                    roomId = room.networkId,
                    busy = busy,
                    onCreate = { openDialog(RoomDetailDialog.CreateInvite) },
                    onRevoke = { openDialog(RoomDetailDialog.RevokeInvite(it)) },
                    onLoadUses = { viewModel.loadInviteUses(room.networkId, it) },
                    onClearUses = viewModel::clearInviteUses,
                )
            }
        }

        if (readOnly) {
            SecondaryButton(
                text = "移除只读共享",
                onClick = { openDialog(RoomDetailDialog.LeaveRoom) },
                enabled = !busy,
            )
        }
        Spacer(Modifier.height(8.dp))
    }

    val reveal = state.revealedInvite
    if (reveal != null && reveal.roomId == room.networkId) {
        InviteRevealDialog(
            code = reveal.code,
            onDismiss = viewModel::dismissRevealedInvite,
        )
    } else {
        dialog?.let { active ->
            RoomDetailDialogs(
                dialog = active,
                room = room,
                state = state,
                viewModel = viewModel,
                onDismiss = { dialog = null },
            )
        }
    }
}

@Composable
private fun RoomNetworkCard(
    network: TunnelUiState,
    networkActionError: String?,
    busy: Boolean,
    onEnter: () -> Unit,
    onDisconnect: () -> Unit,
    onClearFeedback: () -> Unit,
) {
    val colors = AppTheme.colors
    val active = tunnelIsActive(network)
    val disconnecting = network.phase == TunnelPhase.DISCONNECTING
    val statusTone = when (network.phase) {
        TunnelPhase.CONNECTED -> PillTone.PRIMARY
        TunnelPhase.CONNECTING, TunnelPhase.DISCONNECTING -> PillTone.WARN
        TunnelPhase.ERROR -> PillTone.DANGER
        TunnelPhase.IDLE -> PillTone.NEUTRAL
    }
    AppCard {
        Row(
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(13.dp),
        ) {
            IconTile(Icons.Outlined.Shield, size = 48.dp)
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    text = "组网连接",
                    style = MaterialTheme.typography.titleLarge,
                    color = colors.textPrimary,
                )
                StatusPill(
                    text = tunnelStatusLabel(network),
                    tone = statusTone,
                )
            }
        }
        Spacer(Modifier.height(12.dp))
        Text(
            text = tunnelStatusDescription(network),
            style = MaterialTheme.typography.bodyMedium,
            color = colors.textSecondary,
        )
        if (active) {
            Spacer(Modifier.height(12.dp))
            HorizontalDivider(color = colors.line)
            Spacer(Modifier.height(12.dp))
            KeyValueRow(
                "连接范围",
                "${network.connectedRoomIds.size} 个已加入且可组网的房间",
            )
            network.triggerRoomName?.takeIf { it.isNotBlank() }?.let { entry ->
                KeyValueRow("本次入口", entry)
            }
        }
        val errorMessage = networkActionError
            ?: if (network.phase == TunnelPhase.ERROR) network.message else null
        if (!errorMessage.isNullOrBlank()) {
            Spacer(Modifier.height(12.dp))
            InlineNotice(
                message = errorMessage,
                actionLabel = if (networkActionError != null) "关闭" else null,
                onAction = if (networkActionError != null) onClearFeedback else null,
            )
        }
        Spacer(Modifier.height(14.dp))
        if (active) {
            SecondaryButton(
                text = if (disconnecting) "断开中…" else "断开组网",
                onClick = onDisconnect,
                enabled = !disconnecting,
                icon = Icons.Outlined.Lock,
            )
        } else {
            PrimaryButton(
                text = if (network.phase == TunnelPhase.ERROR) "重新进入房间" else "进入房间",
                onClick = onEnter,
                enabled = !busy,
                loading = network.phase == TunnelPhase.CONNECTING,
            )
        }
    }
}

@Composable
private fun DetailHeader(
    title: String,
    subtitle: String,
    onBack: () -> Unit,
    onRefresh: () -> Unit,
    refreshEnabled: Boolean,
) {
    val colors = AppTheme.colors
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.Top,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        IconButton(
            onClick = onBack,
            modifier = Modifier.size(48.dp),
        ) {
            Icon(
                imageVector = Icons.AutoMirrored.Outlined.ArrowBack,
                contentDescription = "返回房间列表",
                tint = colors.textPrimary,
                modifier = Modifier.size(23.dp),
            )
        }
        Column(
            modifier = Modifier
                .weight(1f)
                .padding(top = 4.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text(
                text = "房间详情",
                style = MaterialTheme.typography.labelMedium,
                color = colors.primaryStrong,
            )
            Text(
                text = title,
                style = MaterialTheme.typography.headlineMedium,
                color = colors.textPrimary,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.semantics { heading() },
            )
            Text(
                text = subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = colors.textSecondary,
            )
        }
        ScreenRefreshButton(
            onClick = onRefresh,
            enabled = refreshEnabled,
            contentDescription = "刷新房间详情",
        )
    }
}

@Composable
private fun RoomOverviewCard(
    room: RoomInfo,
    owner: Boolean,
    pending: Boolean,
    readOnly: Boolean,
    busy: Boolean,
    onJoin: () -> Unit,
    onLeave: () -> Unit,
) {
    val colors = AppTheme.colors
    AppCard {
        Row(
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(13.dp),
        ) {
            IconTile(
                icon = if (pending || readOnly) Icons.Outlined.Lock else Icons.Outlined.MeetingRoom,
                size = 48.dp,
            )
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(7.dp)) {
                Text(
                    text = "房间概览",
                    style = MaterialTheme.typography.titleLarge,
                    color = colors.textPrimary,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    StatusPill(
                        text = roomStatusLabel(room),
                        tone = when {
                            pending -> PillTone.WARN
                            readOnly -> PillTone.NEUTRAL
                            room.joined -> PillTone.PRIMARY
                            else -> PillTone.NEUTRAL
                        },
                    )
                    if (owner) StatusPill("房主", PillTone.PRIMARY)
                }
            }
        }

        Spacer(Modifier.height(14.dp))
        HorizontalDivider(color = colors.line)
        Spacer(Modifier.height(14.dp))
        Column(verticalArrangement = Arrangement.spacedBy(11.dp)) {
            KeyValueRow("归属", roomOwnerLine(room))
            room.serverGroup?.let { KeyValueRow("服务器组", roomGroupLabel(it)) }
            if (!pending && !readOnly) {
                room.virtualCidr?.takeIf { it.isNotBlank() }?.let {
                    KeyValueRow("虚拟网段", it)
                }
                KeyValueRow(
                    "本机虚拟 IP",
                    room.virtualIpv4?.takeIf { it.isNotBlank() } ?: "未分配",
                )
                KeyValueRow(
                    "中心成员",
                    "${room.memberCount} 人 · 在线 ${room.onlineMemberCount} 人",
                )
                if (owner && room.pendingRequestCount > 0) {
                    KeyValueRow("待确认申请", "${room.pendingRequestCount} 个（不计入成员数）")
                }
                if (owner && room.syncFailedCount > 0) {
                    KeyValueRow("同步失败", "${room.syncFailedCount} 台")
                }
            }
        }

        if (pending) {
            Spacer(Modifier.height(12.dp))
            InlineNotice(
                message = "加入申请待房主确认；确认前不显示成员、虚拟 IP 或其他房间详情。",
                error = false,
            )
        } else if (readOnly) {
            Spacer(Modifier.height(12.dp))
            InlineNotice(
                message = "只读共享仅显示房间基本信息，不提供虚拟 IP、成员详情、备注或组网入口。",
                error = false,
            )
        }

        if (!pending && !readOnly) {
            Spacer(Modifier.height(14.dp))
            when {
                !room.shared && !room.joined -> PrimaryButton(
                    text = "当前设备加入房间",
                    onClick = onJoin,
                    enabled = !busy,
                )
                room.joined || room.shared -> SecondaryButton(
                    text = if (room.shared) "退出共享房间" else "当前设备退出房间",
                    onClick = onLeave,
                    enabled = !busy,
                )
            }
        }
        if (readOnly) {
            Spacer(Modifier.height(14.dp))
            DangerButton(
                text = "移除只读共享",
                onClick = onLeave,
                enabled = !busy,
            )
        }
    }
}

@Composable
private fun RoomManagementCard(
    room: RoomInfo,
    owner: Boolean,
    busy: Boolean,
    onRename: () -> Unit,
    onRotateSecret: () -> Unit,
    onResync: () -> Unit,
    onDelete: () -> Unit,
) {
    if (!owner) return
    AppCard {
        SectionHeader(
            title = "房间管理",
            subtitle = "房间所有权不可转让；管理员在客户端中也只能管理自己创建的房间。",
        )
        Spacer(Modifier.height(14.dp))
        Column(verticalArrangement = Arrangement.spacedBy(9.dp)) {
            SecondaryButton(
                text = "重命名房间",
                onClick = onRename,
                enabled = !busy,
                icon = Icons.Outlined.Edit,
            )
            SecondaryButton(
                text = "重试整屋共享同步",
                onClick = onResync,
                enabled = !busy,
                icon = Icons.Outlined.Sync,
            )
            DangerButton(
                text = "轮换网络密钥",
                onClick = onRotateSecret,
                enabled = !busy,
            )
            DangerButton(
                text = "删除房间",
                onClick = onDelete,
                enabled = !busy,
            )
        }
        if (room.syncFailedCount > 0) {
            Spacer(Modifier.height(12.dp))
            InlineNotice(
                message = "当前有 ${room.syncFailedCount} 台共享设备配置下发失败，可先执行整屋同步重试。",
                error = false,
            )
        }
    }
}

@Composable
private fun MembersSection(
    state: AppUiState,
    room: RoomInfo,
    busy: Boolean,
    onRetry: () -> Unit,
    onEdit: (RoomMemberInfo) -> Unit,
    onRemove: (RoomMemberInfo) -> Unit,
    onRejectShare: (String) -> Unit,
    onApproveShare: (String) -> Unit,
    onRejectShareAction: (String) -> Unit,
) {
    val info = state.roomDetail.members
    val canManage = info?.canManage == true
    val requests = pendingMembers(info)
    val visible = visibleMembers(info)
    val shownCount = if (info != null) visible.size.toLong() else room.memberCount
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        SectionHeader(
            title = "房间成员",
            subtitle = "成员 $shownCount 人；待确认申请不计入成员数，也不展示申请人信息。",
        )
        if (info == null && state.roomDetail.membersLoading) {
            LoadingStateCard("正在读取成员详情")
        }
        state.roomDetail.membersError?.let { message ->
            InlineNotice(message = message, actionLabel = "重试", onAction = onRetry)
        }
        if (requests.isNotEmpty() && canManage) {
            AppCard {
                SectionHeader(
                    title = "待确认申请（${requests.size}）",
                    subtitle = "确认前不分配配置、地址，也不计入房间成员数。",
                )
                Spacer(Modifier.height(12.dp))
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    requests.forEachIndexed { index, member ->
                        if (index > 0) HorizontalDivider(color = AppTheme.colors.line)
                        PendingRequestRow(
                            member = member,
                            busy = busy,
                            onApprove = onApproveShare,
                            onReject = onRejectShare,
                        )
                    }
                }
            }
        }
        if (info != null && visible.isEmpty()) {
            AppCard {
                Text(
                    text = "当前没有已生效的房间成员。",
                    style = MaterialTheme.typography.bodyMedium,
                    color = AppTheme.colors.textSecondary,
                )
            }
        }
        visible.forEach { member ->
            MemberCard(
                room = room,
                member = member,
                canManage = canManage,
                busy = busy,
                onEdit = { onEdit(member) },
                onRemove = { onRemove(member) },
            )
        }
    }
}

@Composable
private fun PendingRequestRow(
    member: RoomMemberInfo,
    busy: Boolean,
    onApprove: (String) -> Unit,
    onReject: (String) -> Unit,
) {
    val colors = AppTheme.colors
    val shareId = member.shareId.orEmpty()
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            IconTile(icon = Icons.Outlined.PersonAdd, size = 40.dp)
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = "新的加入申请",
                    style = MaterialTheme.typography.titleSmall,
                    color = colors.textPrimary,
                )
                Text(
                    text = "申请加入当前房间，需房主确认后才下发配置；申请人不展示成员详情。",
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.textSecondary,
                )
            }
            StatusPill("待确认", PillTone.WARN)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            SecondaryButton(
                text = "拒绝",
                onClick = { if (shareId.isNotBlank()) onReject(shareId) },
                enabled = !busy && shareId.isNotBlank(),
                modifier = Modifier.weight(1f),
            )
            PrimaryButton(
                text = "允许",
                onClick = { if (shareId.isNotBlank()) onApprove(shareId) },
                enabled = !busy && shareId.isNotBlank(),
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun MemberCard(
    room: RoomInfo,
    member: RoomMemberInfo,
    canManage: Boolean,
    busy: Boolean,
    onEdit: () -> Unit,
    onRemove: () -> Unit,
) {
    val colors = AppTheme.colors
    val showDetails = canShowMemberDetails(room, member)
    val readOnlyMember = isReadOnlyShareMember(member)
    val editable = canEditMember(room, member, canManage)
    val removable = canRemoveRoomMember(room, member, canManage)
    AppCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            IconTile(
                icon = if (readOnlyMember) Icons.Outlined.Lock else Icons.Outlined.MeetingRoom,
                size = 42.dp,
            )
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    text = memberName(member),
                    style = MaterialTheme.typography.titleMedium,
                    color = colors.textPrimary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    StatusPill(
                        text = if (member.online) "在线" else "离线",
                        tone = if (member.online) PillTone.PRIMARY else PillTone.NEUTRAL,
                    )
                    if (member.isSelf) StatusPill("当前设备", PillTone.PRIMARY)
                }
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    StatusPill(memberKindLabel(member.kind), PillTone.NEUTRAL)
                    if (readOnlyMember) StatusPill("只读共享", PillTone.NEUTRAL)
                    if (showDetails && !member.fixedIpv4.isNullOrBlank()) {
                        StatusPill("固定 IP", PillTone.PRIMARY)
                    }
                    if (member.syncFailed) {
                        StatusPill("同步失败", PillTone.DANGER)
                    } else if (member.shareState == "pending") {
                        StatusPill("同步中", PillTone.WARN)
                    }
                }
            }
        }

        if (showDetails) {
            Spacer(Modifier.height(12.dp))
            HorizontalDivider(color = colors.line)
            Spacer(Modifier.height(12.dp))
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                KeyValueRow("虚拟 IP", memberAddressLabel(member))
                KeyValueRow("系统", deviceOsLabel(member.os))
                KeyValueRow("版本", safeDisplayText(member.version, "未记录"))
                KeyValueRow("最后在线", memberLastSeenLabel(member))
                KeyValueRow("备注", memberNoteLabel(member))
            }
        } else if (readOnlyMember) {
            Spacer(Modifier.height(10.dp))
            Text(
                text = "只读共享成员不显示虚拟 IP、系统、版本、最后在线与备注。",
                style = MaterialTheme.typography.bodySmall,
                color = colors.textSecondary,
            )
        }

        if (editable || removable) {
            Spacer(Modifier.height(12.dp))
            BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
                val stacked = maxWidth < 300.dp || LocalDensity.current.fontScale > 1.15f
                val editButton: @Composable (Modifier) -> Unit = { modifier ->
                    SecondaryButton(
                        text = "编辑成员",
                        onClick = onEdit,
                        enabled = !busy,
                        icon = Icons.Outlined.Edit,
                        modifier = modifier,
                    )
                }
                val removeButton: @Composable (Modifier) -> Unit = { modifier ->
                    DangerButton(
                        text = when {
                            member.friendUserId != null && member.kind == "invite" -> "移出成员"
                            member.friendUserId != null -> "撤销共享"
                            else -> "移出房间"
                        },
                        onClick = onRemove,
                        enabled = !busy,
                        modifier = modifier,
                    )
                }
                if (stacked) {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (editable) editButton(Modifier)
                        if (removable) removeButton(Modifier)
                    }
                } else {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (editable) editButton(Modifier.weight(1f))
                        if (removable) removeButton(Modifier.weight(1f))
                    }
                }
            }
        } else if (member.isSelf) {
            Spacer(Modifier.height(10.dp))
            Text(
                text = "当前设备不能从房间成员中移除。",
                style = MaterialTheme.typography.bodySmall,
                color = colors.muted,
            )
        }
    }
}

@Composable
private fun InvitesSection(
    state: AppUiState,
    roomId: String,
    busy: Boolean,
    onCreate: () -> Unit,
    onRevoke: (RoomInviteInfo) -> Unit,
    onLoadUses: (String) -> Unit,
    onClearUses: () -> Unit,
) {
    val detail = state.roomDetail
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        SectionHeader(
            title = "邀请码",
            subtitle = "明文邀请码只在创建响应中显示一次，列表不保留明文。",
            trailing = {
                TextButton(
                    onClick = onCreate,
                    enabled = !busy,
                    modifier = Modifier.heightIn(min = 48.dp),
                ) {
                    Text("生成邀请码", color = AppTheme.colors.primaryStrong, fontWeight = FontWeight.SemiBold)
                }
            },
        )
        detail.invitesError?.let { InlineNotice(message = it) }
        if (detail.invitesLoading && detail.invites.isEmpty()) {
            LoadingStateCard("正在读取邀请码")
        }
        if (!detail.invitesLoading && detail.invites.isEmpty()) {
            AppCard {
                Text(
                    text = "当前没有邀请码记录。",
                    style = MaterialTheme.typography.bodyMedium,
                    color = AppTheme.colors.textSecondary,
                )
            }
        }
        detail.invites.forEach { invite ->
            InviteCard(
                invite = invite,
                busy = busy,
                usesExpanded = detail.inviteUsesInviteId == invite.inviteId,
                usesLoading = detail.inviteUsesLoading,
                usesError = detail.inviteUsesError,
                uses = detail.inviteUses,
                onRevoke = { onRevoke(invite) },
                onToggleUses = {
                    if (detail.inviteUsesInviteId == invite.inviteId) {
                        onClearUses()
                    } else {
                        onLoadUses(invite.inviteId)
                    }
                },
            )
        }
    }
}

@Composable
private fun InviteCard(
    invite: RoomInviteInfo,
    busy: Boolean,
    usesExpanded: Boolean,
    usesLoading: Boolean,
    usesError: String?,
    uses: List<dev.bintier.control.data.InviteUseInfo>,
    onRevoke: () -> Unit,
    onToggleUses: () -> Unit,
) {
    val colors = AppTheme.colors
    val status = inviteStatusLabel(invite)
    AppCard {
        Row(
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            IconTile(icon = Icons.Outlined.Key, size = 42.dp)
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(5.dp)) {
                Text(
                    text = "邀请码记录",
                    style = MaterialTheme.typography.titleMedium,
                    color = colors.textPrimary,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    StatusPill(
                        text = status,
                        tone = when (status) {
                            "有效" -> PillTone.PRIMARY
                            "已过期", "已用尽" -> PillTone.WARN
                            "已吊销" -> PillTone.DANGER
                            else -> PillTone.NEUTRAL
                        },
                    )
                    if (invite.requiresApproval) StatusPill("需房主确认", PillTone.WARN)
                }
            }
        }
        Spacer(Modifier.height(11.dp))
        Column(verticalArrangement = Arrangement.spacedBy(9.dp)) {
            KeyValueRow("使用次数", "${invite.usedCount} / ${invite.maxUses}")
            KeyValueRow("有效期", inviteTimeLabel(invite))
            KeyValueRow("创建时间", formatTimestamp(invite.createdAt).ifBlank { "未记录" })
        }
        Spacer(Modifier.height(10.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            TextButton(
                onClick = onToggleUses,
                modifier = Modifier.heightIn(min = 48.dp),
            ) {
                Text(
                    text = if (usesExpanded) "收起记录" else "使用记录",
                    color = colors.primaryStrong,
                    fontWeight = FontWeight.SemiBold,
                )
            }
            if (!invite.revoked) {
                TextButton(
                    onClick = onRevoke,
                    enabled = !busy,
                    modifier = Modifier.heightIn(min = 48.dp),
                ) {
                    Text("吊销", color = colors.danger, fontWeight = FontWeight.SemiBold)
                }
            }
        }
        if (usesExpanded) {
            Spacer(Modifier.height(10.dp))
            HorizontalDivider(color = colors.line)
            Spacer(Modifier.height(10.dp))
            when {
                usesLoading -> Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(9.dp),
                ) {
                    Icon(Icons.Outlined.Refresh, contentDescription = null, tint = colors.muted)
                    Text("正在读取使用记录", style = MaterialTheme.typography.bodySmall, color = colors.textSecondary)
                }
                usesError != null -> InlineNotice(message = usesError)
                uses.isEmpty() -> Text(
                    text = "暂无使用记录。",
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.textSecondary,
                )
                else -> Column(verticalArrangement = Arrangement.spacedBy(9.dp)) {
                    uses.forEachIndexed { index, use ->
                        if (index > 0) HorizontalDivider(color = colors.line)
                        Text(
                            text = "${inviteUseDisplayName(use.username)} · ${inviteUseDeviceName(use.deviceName)}",
                            style = MaterialTheme.typography.bodyMedium,
                            color = colors.textPrimary,
                            fontWeight = FontWeight.Medium,
                        )
                        Text(
                            text = "${inviteUseStatusLabel(use.status)} · ${inviteUseShareStateLabel(use.shareState)}",
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.textSecondary,
                        )
                        Text(
                            text = "申请 ${formatTimestamp(use.createdAt).ifBlank { "未记录" }} · 更新 ${formatTimestamp(use.updatedAt).ifBlank { "未记录" }}",
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.muted,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun InviteRevealDialog(
    code: String,
    onDismiss: () -> Unit,
) {
    val colors = AppTheme.colors
    val clipboard = LocalClipboardManager.current
    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = colors.surface,
        titleContentColor = colors.textPrimary,
        textContentColor = colors.textSecondary,
        shape = RoundedCornerShape(24.dp),
        title = { Text("邀请码已生成") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                Text(
                    text = "明文邀请码仅显示本次，关闭后将无法再次查看。",
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.textSecondary,
                )
                Surface(
                    shape = RoundedCornerShape(16.dp),
                    color = colors.primarySoft,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    SelectionContainer {
                        Text(
                            text = code,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 16.dp),
                            color = colors.onPrimarySoft,
                            fontSize = 20.sp,
                            lineHeight = 28.sp,
                            fontWeight = FontWeight.Bold,
                            fontFamily = FontFamily.Monospace,
                        )
                    }
                }
                SecondaryButton(
                    text = "复制邀请码",
                    onClick = { clipboard.setText(AnnotatedString(code)) },
                    icon = Icons.Outlined.ContentCopy,
                )
            }
        },
        confirmButton = {
            TextButton(
                onClick = onDismiss,
                modifier = Modifier.heightIn(min = 48.dp),
            ) {
                Text("已记录并关闭", color = colors.primaryStrong, fontWeight = FontWeight.SemiBold)
            }
        },
    )
}

@Composable
private fun RoomDetailDialogs(
    dialog: RoomDetailDialog,
    room: RoomInfo,
    state: AppUiState,
    viewModel: AppViewModel,
    onDismiss: () -> Unit,
) {
    val busy = state.roomBusyAction != null
    when (dialog) {
        RoomDetailDialog.Rename -> RenameRoomDialog(room, state, busy, viewModel::renameRoom, onDismiss)
        RoomDetailDialog.Delete -> DeleteRoomDialog(room, state, busy, viewModel::deleteRoom, onDismiss)
        RoomDetailDialog.RotateSecret -> RotateSecretDialog(room, state, busy, viewModel::rotateRoomSecret, onDismiss)
        RoomDetailDialog.CreateInvite -> CreateInviteDialog(room, state, busy, viewModel::createInvite, onDismiss)
        RoomDetailDialog.LeaveRoom -> LeaveRoomDialog(room, state, busy, viewModel::leaveRoom, onDismiss)
        is RoomDetailDialog.EditMember -> EditMemberDialog(
            room = room,
            member = dialog.member,
            state = state,
            busy = busy,
            onSave = viewModel::updateRoomMember,
            onDismiss = onDismiss,
        )
        is RoomDetailDialog.RemoveMember -> RemoveMemberDialog(
            roomId = room.networkId,
            member = dialog.member,
            state = state,
            busy = busy,
            onRemove = viewModel::removeRoomMember,
            onDismiss = onDismiss,
        )
        is RoomDetailDialog.RevokeInvite -> RevokeInviteDialog(
            roomId = room.networkId,
            invite = dialog.invite,
            state = state,
            busy = busy,
            onRevoke = viewModel::revokeInvite,
            onDismiss = onDismiss,
        )
        is RoomDetailDialog.RejectShare -> RejectShareDialog(
            roomId = room.networkId,
            shareId = dialog.shareId,
            state = state,
            busy = busy,
            onReject = viewModel::rejectRoomShare,
            onDismiss = onDismiss,
        )
    }
}

@Composable
private fun CloseOnActionSuccess(
    state: AppUiState,
    submitted: Boolean,
    action: String,
    onDismiss: () -> Unit,
) {
    val result = state.roomActionResult
    LaunchedEffect(result?.serial) {
        if (submitted && result != null && result.action == action) onDismiss()
    }
}

@Composable
private fun RenameRoomDialog(
    room: RoomInfo,
    state: AppUiState,
    busy: Boolean,
    onRename: (String, String) -> Unit,
    onDismiss: () -> Unit,
) {
    var name by remember(room.networkId) { mutableStateOf(room.displayName) }
    var submitted by remember { mutableStateOf(false) }
    val error = if (name.isNotEmpty()) validateRoomName(name) else null
    CloseOnActionSuccess(state, submitted, "rename-room", onDismiss)
    AppFormDialog(
        title = "重命名房间",
        onDismiss = onDismiss,
        confirmLabel = "保存名称",
        onConfirm = {
            submitted = true
            onRename(room.networkId, name)
        },
        busy = busy,
        confirmEnabled = validateRoomName(name) == null,
    ) {
        AppTextField(
            value = name,
            onValueChange = { value ->
                if (value.codePointCount(0, value.length) <= 40) name = value
            },
            label = "房间名称",
            error = error,
            supportingText = "${name.codePointCount(0, name.length)}/40",
            enabled = !busy,
        )
        state.roomActionError?.let { InlineNotice(message = it) }
        Text(
            text = "仅修改展示名称，组网模式、虚拟网段与网络密钥保持不变。",
            style = MaterialTheme.typography.bodySmall,
            color = AppTheme.colors.textSecondary,
        )
    }
}

@Composable
private fun DeleteRoomDialog(
    room: RoomInfo,
    state: AppUiState,
    busy: Boolean,
    onDelete: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    var submitted by remember { mutableStateOf(false) }
    CloseOnActionSuccess(state, submitted, "delete-room", onDismiss)
    ConfirmDialog(
        title = "删除房间",
        message = "删除「${roomDisplayName(room)}」后，房间、成员关系与联系人共享将一并清理，且无法恢复。",
        confirmLabel = "删除房间",
        onConfirm = {
            submitted = true
            onDelete(room.networkId)
        },
        onDismiss = onDismiss,
        busy = busy,
        destructive = true,
        errorMessage = state.roomActionError,
    )
}

@Composable
private fun RotateSecretDialog(
    room: RoomInfo,
    state: AppUiState,
    busy: Boolean,
    onRotate: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    var submitted by remember { mutableStateOf(false) }
    CloseOnActionSuccess(state, submitted, "rotate-secret", onDismiss)
    ConfirmDialog(
        title = "轮换网络密钥",
        message = "轮换后新密钥不会返回客户端。现有成员设备需要重新同步或重连后才会使用新密钥，部分共享可能需要重试同步。",
        confirmLabel = "轮换密钥",
        onConfirm = {
            submitted = true
            onRotate(room.networkId)
        },
        onDismiss = onDismiss,
        busy = busy,
        destructive = true,
        errorMessage = state.roomActionError,
    )
}

@Composable
private fun CreateInviteDialog(
    room: RoomInfo,
    state: AppUiState,
    busy: Boolean,
    onCreate: (String, Int, Int, Boolean) -> Unit,
    onDismiss: () -> Unit,
) {
    var hours by remember { mutableStateOf("24") }
    var maxUses by remember { mutableStateOf("1") }
    var requiresApproval by remember { mutableStateOf(false) }
    var submitted by remember { mutableStateOf(false) }
    val (parsedHours, hoursError) = validateInviteHours(hours)
    val (parsedUses, usesError) = validateInviteMaxUses(maxUses)
    CloseOnActionSuccess(state, submitted, "create-invite", onDismiss)
    AppFormDialog(
        title = "生成邀请码",
        subtitle = "邀请码明文只在创建成功后显示一次。",
        onDismiss = onDismiss,
        confirmLabel = "生成",
        onConfirm = {
            val h = parsedHours ?: return@AppFormDialog
            val u = parsedUses ?: return@AppFormDialog
            submitted = true
            onCreate(room.networkId, h, u, requiresApproval)
        },
        busy = busy,
        confirmEnabled = hoursError == null && usesError == null,
    ) {
        AppTextField(
            value = hours,
            onValueChange = { hours = it.filter(Char::isDigit).take(3) },
            label = "有效期（小时）",
            supportingText = "1–168 小时",
            error = hoursError,
            enabled = !busy,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
        )
        AppTextField(
            value = maxUses,
            onValueChange = { maxUses = it.filter(Char::isDigit).take(2) },
            label = "可用次数",
            supportingText = "1–50 次",
            error = usesError,
            enabled = !busy,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
        )
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = "加入需要房主确认",
                    style = MaterialTheme.typography.titleSmall,
                    color = AppTheme.colors.textPrimary,
                )
                Text(
                    text = "待确认申请不分配配置、地址，也不计入成员数。",
                    style = MaterialTheme.typography.bodySmall,
                    color = AppTheme.colors.textSecondary,
                )
            }
            Switch(
                checked = requiresApproval,
                onCheckedChange = { requiresApproval = it },
                enabled = !busy,
            )
        }
        state.roomActionError?.let { InlineNotice(message = it) }
    }
}

@Composable
private fun LeaveRoomDialog(
    room: RoomInfo,
    state: AppUiState,
    busy: Boolean,
    onLeave: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    var submitted by remember { mutableStateOf(false) }
    CloseOnActionSuccess(state, submitted, "leave-room", onDismiss)
    val message = when {
        isReadOnlySharedRoom(room) -> "将该只读共享从房间列表移除？此操作不会影响房主的房间。"
        room.shared -> "退出共享房间将撤销当前账号收到的房间共享。"
        isRoomOwner(room) -> "当前设备将退出房间成员关系，房间所有权与管理权限保持不变，所有权不可转让。"
        else -> "确认退出该房间？退出后当前设备不再是房间成员。"
    }
    ConfirmDialog(
        title = when {
            isReadOnlySharedRoom(room) -> "移除只读共享"
            room.shared -> "退出共享房间"
            else -> "退出房间"
        },
        message = message,
        confirmLabel = if (isReadOnlySharedRoom(room)) "移除" else "确认退出",
        onConfirm = {
            submitted = true
            onLeave(room.networkId)
        },
        onDismiss = onDismiss,
        busy = busy,
        destructive = room.shared || !isRoomOwner(room),
        errorMessage = state.roomActionError,
    )
}

@Composable
private fun EditMemberDialog(
    room: RoomInfo,
    member: RoomMemberInfo,
    state: AppUiState,
    busy: Boolean,
    onSave: (String, String, String, String) -> Unit,
    onDismiss: () -> Unit,
) {
    var ip by remember(member.key) { mutableStateOf(member.fixedIpv4.orEmpty()) }
    var note by remember(member.key) { mutableStateOf(member.note.orEmpty()) }
    var submitted by remember { mutableStateOf(false) }
    val ipError = if (ip.isNotBlank()) validateFixedIpv4(ip, room.virtualCidr) else null
    val noteError = validateMemberNote(note)
    val serverError = state.roomActionError
    CloseOnActionSuccess(state, submitted, "update-member", onDismiss)
    AppFormDialog(
        title = "编辑成员",
        subtitle = memberName(member),
        onDismiss = onDismiss,
        confirmLabel = "保存",
        onConfirm = {
            submitted = true
            onSave(room.networkId, member.key, ip, note)
        },
        busy = busy,
        confirmEnabled = ipError == null && noteError == null,
    ) {
        AppTextField(
            value = ip,
            onValueChange = { ip = it.trim() },
            label = "固定虚拟 IP",
            placeholder = "留空使用自动分配",
            supportingText = "留空恢复自动分配；地址必须位于 ${room.virtualCidr ?: "房间网段"} 可用主机范围。",
            error = ipError,
            enabled = !busy,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
        )
        AppTextField(
            value = note,
            onValueChange = {
                if (it.codePointCount(0, it.length) <= MEMBER_NOTE_MAX_CHARS) note = it
            },
            label = "成员备注",
            placeholder = "留空清除备注",
            supportingText = "${note.codePointCount(0, note.length)}/$MEMBER_NOTE_MAX_CHARS；留空清除备注",
            error = noteError,
            enabled = !busy,
            singleLine = false,
            minLines = 2,
            maxLines = 3,
        )
        if (serverError != null) InlineNotice(message = serverError)
        Text(
            text = "中心会校验 IP 冲突与网段范围；成员退出后固定地址与备注会回收。",
            style = MaterialTheme.typography.bodySmall,
            color = AppTheme.colors.textSecondary,
        )
    }
}

@Composable
private fun RemoveMemberDialog(
    roomId: String,
    member: RoomMemberInfo,
    state: AppUiState,
    busy: Boolean,
    onRemove: (String, String) -> Unit,
    onDismiss: () -> Unit,
) {
    var submitted by remember { mutableStateOf(false) }
    CloseOnActionSuccess(state, submitted, "remove-member", onDismiss)
    val isShared = member.friendUserId != null
    val message = when {
        isShared && member.kind == "invite" ->
            "将该邀请成员移出房间？中心会撤销其共享配置并回收成员备注；已建立的连接会在设备下次同步或重连时失效。"
        isShared ->
            "撤销对该联系人的房间共享？中心会从托管配置中移除该设备；已建立的连接会在对方下次同步或重连时失效。"
        else ->
            "将该设备移出房间？固定虚拟 IP 与成员备注会被回收；已建立的连接会在设备下次同步或重连时失效。"
    }
    ConfirmDialog(
        title = when {
            isShared && member.kind == "invite" -> "移出邀请成员"
            isShared -> "撤销房间共享"
            else -> "移出房间成员"
        },
        message = message,
        confirmLabel = if (isShared) "确认移除" else "移出房间",
        onConfirm = {
            submitted = true
            onRemove(roomId, member.key)
        },
        onDismiss = onDismiss,
        busy = busy,
        destructive = true,
        errorMessage = state.roomActionError,
    )
}

@Composable
private fun RevokeInviteDialog(
    roomId: String,
    invite: RoomInviteInfo,
    state: AppUiState,
    busy: Boolean,
    onRevoke: (String, String) -> Unit,
    onDismiss: () -> Unit,
) {
    var submitted by remember { mutableStateOf(false) }
    CloseOnActionSuccess(state, submitted, "revoke-invite", onDismiss)
    ConfirmDialog(
        title = "吊销邀请码",
        message = "吊销后该邀请码不可再使用，相关待确认申请会被取消，邀请名额退回。",
        confirmLabel = "吊销",
        onConfirm = {
            submitted = true
            onRevoke(roomId, invite.inviteId)
        },
        onDismiss = onDismiss,
        busy = busy,
        destructive = true,
        errorMessage = state.roomActionError,
    )
}

@Composable
private fun RejectShareDialog(
    roomId: String,
    shareId: String,
    state: AppUiState,
    busy: Boolean,
    onReject: (String, String) -> Unit,
    onDismiss: () -> Unit,
) {
    var submitted by remember { mutableStateOf(false) }
    CloseOnActionSuccess(state, submitted, "reject-share", onDismiss)
    ConfirmDialog(
        title = "拒绝加入申请",
        message = "拒绝后该申请失效，邀请名额会退回；不会下发任何成员配置。",
        confirmLabel = "拒绝申请",
        onConfirm = {
            submitted = true
            onReject(roomId, shareId)
        },
        onDismiss = onDismiss,
        busy = busy,
        destructive = true,
        errorMessage = state.roomActionError,
    )
}
