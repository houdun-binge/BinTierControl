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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Block
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.Devices
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.LockOpen
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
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
import dev.bintier.control.data.BlockedDeviceInfo
import dev.bintier.control.data.DeviceInfo
import dev.bintier.control.data.DeviceRoomInfo
import dev.bintier.control.domain.DEVICE_ALIAS_MAX_CHARS
import dev.bintier.control.domain.blockedDeviceDisplayName
import dev.bintier.control.domain.canRemoveOrBlockDevice
import dev.bintier.control.domain.deviceDisplayName
import dev.bintier.control.domain.safeDisplayText
import dev.bintier.control.domain.validateDeviceAlias
import dev.bintier.control.ui.blockedTimestampLabel
import dev.bintier.control.ui.deviceLastSeenLabel
import dev.bintier.control.ui.deviceOsLabel
import dev.bintier.control.ui.deviceRoomLabel
import dev.bintier.control.ui.components.AppCard
import dev.bintier.control.ui.components.AppFormDialog
import dev.bintier.control.ui.components.AppTextField
import dev.bintier.control.ui.components.ConfirmDialog
import dev.bintier.control.ui.components.DangerButton
import dev.bintier.control.ui.components.EmptyStateCard
import dev.bintier.control.ui.components.IconTile
import dev.bintier.control.ui.components.InlineNotice
import dev.bintier.control.ui.components.KeyValueRow
import dev.bintier.control.ui.components.LoadingStateCard
import dev.bintier.control.ui.components.MetricTile
import dev.bintier.control.ui.components.PageHeader
import dev.bintier.control.ui.components.PillTone
import dev.bintier.control.ui.components.ScreenRefreshButton
import dev.bintier.control.ui.components.SecondaryButton
import dev.bintier.control.ui.components.SectionHeader
import dev.bintier.control.ui.components.StatusPill
import dev.bintier.control.ui.theme.AppTheme

private sealed interface DevicesDialog {
    data class Rename(val device: DeviceInfo) : DevicesDialog
    data class Remove(val device: DeviceInfo) : DevicesDialog
    data class Block(val device: DeviceInfo) : DevicesDialog
    data class Unblock(val device: BlockedDeviceInfo) : DevicesDialog
}

@Composable
fun DevicesScreen(
    state: AppUiState,
    viewModel: AppViewModel,
) {
    val colors = AppTheme.colors
    val busy = state.deviceBusyAction != null
    var dialog by remember { mutableStateOf<DevicesDialog?>(null) }
    val openDialog: (DevicesDialog) -> Unit = { next ->
        viewModel.clearDeviceFeedback()
        dialog = next
    }

    LaunchedEffect(state.deviceActionResult?.serial) {
        if (dialog != null && state.deviceActionResult != null) {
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
            eyebrow = "终端管理",
            title = "设备",
            subtitle = "查看当前账号已登记设备、在线状态与房间关联。当前设备不可移除或封禁。",
            trailing = {
                ScreenRefreshButton(
                    onClick = viewModel::refreshDevices,
                    enabled = !state.devicesLoading,
                    contentDescription = "刷新设备",
                )
            },
        )

        state.devicesError?.let { message ->
            InlineNotice(
                message = message,
                actionLabel = "重试",
                onAction = viewModel::refreshDevices,
            )
        }
        state.deviceActionError?.let { InlineNotice(message = it) }
        state.deviceActionResult?.let { InlineNotice(message = it.message, error = false) }

        if (state.devicesLoaded) {
            DevicesSummary(
                devices = state.devices,
                blockedCount = state.blockedDevices.size,
            )
        }

        when {
            state.devicesLoading && state.devices.isEmpty() -> {
                LoadingStateCard("正在同步已登记设备")
            }
            state.devices.isEmpty() && state.devicesError != null && !state.devicesLoading -> {
                EmptyStateCard(
                    icon = Icons.Outlined.Devices,
                    title = "设备列表暂时不可用",
                    body = "当前无法从中心读取设备数据，请检查网络后重试。",
                    actionLabel = "重新加载",
                    onAction = viewModel::refreshDevices,
                )
            }
            state.devices.isEmpty() && state.devicesLoaded -> {
                EmptyStateCard(
                    icon = Icons.Outlined.Devices,
                    title = "暂无已登记设备",
                    body = "当前设备首次完成中心连接并登记后，会显示在这里。",
                )
            }
            state.devices.isNotEmpty() -> {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    state.devices.forEach { device ->
                        DeviceCard(
                            device = device,
                            busy = busy,
                            onRename = { openDialog(DevicesDialog.Rename(device)) },
                            onRemove = { openDialog(DevicesDialog.Remove(device)) },
                            onBlock = { openDialog(DevicesDialog.Block(device)) },
                        )
                    }
                }
            }
            !state.devicesLoading -> LoadingStateCard("等待中心设备数据")
        }

        if (state.devicesLoaded && state.blockedDevices.isNotEmpty()) {
            BlockedDevicesSection(
                blocked = state.blockedDevices,
                busy = busy,
                onUnblock = { openDialog(DevicesDialog.Unblock(it)) },
            )
        }

        Text(
            text = "设备列表仅显示名称、系统、版本与房间关联摘要；不展示设备标识、连接地址、网络密钥或房间虚拟 IP。",
            style = MaterialTheme.typography.bodySmall,
            color = colors.muted,
        )
        Spacer(Modifier.height(6.dp))
    }

    when (val active = dialog) {
        null -> Unit
        is DevicesDialog.Rename -> RenameDeviceDialog(
            device = active.device,
            state = state,
            onDismiss = { dialog = null },
            onRename = viewModel::renameDevice,
        )
        is DevicesDialog.Remove -> ConfirmDialog(
            title = "移除设备",
            message = "移除设备「${safeDisplayText(deviceDisplayName(active.device), "未命名设备")}」？" +
                "中心会清理该设备的房间成员关系、共享与控制面会话。" +
                "已建立的组网连接取决于设备下一次配置同步或重连，不能保证即时切断。" +
                "若设备仍可访问中心，之后可能重新登记。",
            confirmLabel = "移除设备",
            destructive = true,
            busy = state.deviceBusyAction == "remove-device",
            errorMessage = state.deviceActionError,
            onConfirm = { viewModel.removeDevice(active.device.machineId, block = false) },
            onDismiss = { dialog = null },
        )
        is DevicesDialog.Block -> ConfirmDialog(
            title = "封禁设备",
            message = "封禁设备「${safeDisplayText(deviceDisplayName(active.device), "未命名设备")}」？" +
                "中心会清理成员关系、共享与会话，并阻止该设备后续连接中心；可在本页解除封禁。" +
                "已建立的组网连接取决于设备下一次配置同步或重连，不能保证即时切断。",
            confirmLabel = "封禁设备",
            destructive = true,
            busy = state.deviceBusyAction == "block-device",
            errorMessage = state.deviceActionError,
            onConfirm = { viewModel.removeDevice(active.device.machineId, block = true) },
            onDismiss = { dialog = null },
        )
        is DevicesDialog.Unblock -> ConfirmDialog(
            title = "解除封禁",
            message = "解除对「${safeDisplayText(blockedDeviceDisplayName(active.device), "未命名设备")}」的封禁？" +
                "设备下次连接中心时会重新登记。",
            confirmLabel = "解除封禁",
            busy = state.deviceBusyAction == "unblock-device",
            errorMessage = state.deviceActionError,
            onConfirm = { viewModel.unblockDevice(active.device.key) },
            onDismiss = { dialog = null },
        )
    }
}

@Composable
private fun DevicesSummary(
    devices: List<DeviceInfo>,
    blockedCount: Int,
) {
    val metrics = listOf(
        "已登记设备" to devices.size.toString(),
        "在线设备" to devices.count { it.online }.toString(),
        "已封禁设备" to blockedCount.toString(),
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
}

@Composable
private fun DeviceCard(
    device: DeviceInfo,
    busy: Boolean,
    onRename: () -> Unit,
    onRemove: () -> Unit,
    onBlock: () -> Unit,
) {
    val colors = AppTheme.colors
    val name = safeDisplayText(deviceDisplayName(device), "未命名设备")
    val canManage = canRemoveOrBlockDevice(device)
    AppCard {
        Row(
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(13.dp),
        ) {
            IconTile(icon = Icons.Outlined.Devices, size = 46.dp)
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
                    if (device.isSelf) {
                        StatusPill("当前设备", PillTone.PRIMARY)
                    }
                    StatusPill(
                        text = if (device.online) "在线" else "离线",
                        tone = if (device.online) PillTone.PRIMARY else PillTone.NEUTRAL,
                    )
                }
            }
        }

        Spacer(Modifier.height(12.dp))
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            KeyValueRow("系统", deviceOsLabel(device.os, "未上报"))
            KeyValueRow("内核版本", safeDisplayText(device.version, "未上报"))
            if (!device.online) {
                KeyValueRow("最后在线", deviceLastSeenLabel(device))
            }
        }

        Spacer(Modifier.height(12.dp))
        if (device.rooms.isEmpty()) {
            Text(
                text = "尚未加入或关联中心房间。",
                style = MaterialTheme.typography.bodyMedium,
                color = colors.textSecondary,
            )
        } else {
            Text(
                text = "房间关联",
                style = MaterialTheme.typography.titleSmall,
                color = colors.textPrimary,
            )
            Spacer(Modifier.height(7.dp))
            Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
                device.rooms.forEach { room -> DeviceRoomRow(room) }
            }
        }

        if (device.isSelf) {
            Spacer(Modifier.height(12.dp))
            InlineNotice(
                message = "当前设备受保护，不可移除或封禁。",
                error = false,
            )
        }

        Spacer(Modifier.height(14.dp))
        BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
            val stacked = maxWidth < 390.dp || LocalDensity.current.fontScale > 1.15f
            if (stacked) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    SecondaryButton(
                        text = "重命名设备",
                        onClick = onRename,
                        enabled = !busy,
                        icon = Icons.Outlined.Edit,
                    )
                    if (canManage) {
                        SecondaryButton(
                            text = "移除设备",
                            onClick = onRemove,
                            enabled = !busy,
                            icon = Icons.Outlined.DeleteOutline,
                        )
                        DangerButton(
                            text = "封禁设备",
                            onClick = onBlock,
                            enabled = !busy,
                        )
                    }
                }
            } else {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    SecondaryButton(
                        text = "重命名设备",
                        onClick = onRename,
                        enabled = !busy,
                        icon = Icons.Outlined.Edit,
                        modifier = Modifier.weight(1f),
                    )
                    if (canManage) {
                        SecondaryButton(
                            text = "移除设备",
                            onClick = onRemove,
                            enabled = !busy,
                            icon = Icons.Outlined.DeleteOutline,
                            modifier = Modifier.weight(1f),
                        )
                        DangerButton(
                            text = "封禁设备",
                            onClick = onBlock,
                            enabled = !busy,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun DeviceRoomRow(room: DeviceRoomInfo) {
    val colors = AppTheme.colors
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(14.dp),
        color = colors.surfaceSoft,
        border = BorderStroke(1.dp, colors.line),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(
                imageVector = Icons.Outlined.Devices,
                contentDescription = null,
                tint = colors.primaryStrong,
                modifier = Modifier.size(18.dp),
            )
            Text(
                text = deviceRoomLabel(room),
                style = MaterialTheme.typography.bodyMedium,
                color = colors.textPrimary,
                modifier = Modifier.weight(1f),
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun BlockedDevicesSection(
    blocked: List<BlockedDeviceInfo>,
    busy: Boolean,
    onUnblock: (BlockedDeviceInfo) -> Unit,
) {
    val colors = AppTheme.colors
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SectionHeader(
            title = "已封禁设备",
            subtitle = "封禁设备无法重新连接中心；解除后，设备下次连接时会重新登记。",
        )
        blocked.forEach { device ->
            val name = safeDisplayText(blockedDeviceDisplayName(device), "未命名设备")
            AppCard {
                Row(
                    verticalAlignment = Alignment.Top,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    IconTile(
                        icon = Icons.Outlined.Block,
                        size = 42.dp,
                        tint = colors.danger,
                        background = colors.dangerSoft,
                    )
                    Text(
                        text = name,
                        style = MaterialTheme.typography.titleMedium,
                        color = colors.textPrimary,
                        modifier = Modifier
                            .weight(1f)
                            .padding(top = 8.dp),
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Spacer(Modifier.height(12.dp))
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    KeyValueRow("封禁时间", blockedTimestampLabel(device.blockedTime))
                    KeyValueRow("尝试连接", "${device.attemptCount} 次")
                    if (!device.lastAttemptTime.isNullOrBlank()) {
                        KeyValueRow("最近尝试", blockedTimestampLabel(device.lastAttemptTime))
                    }
                }
                Spacer(Modifier.height(12.dp))
                SecondaryButton(
                    text = "解除封禁",
                    onClick = { onUnblock(device) },
                    enabled = !busy,
                    icon = Icons.Outlined.LockOpen,
                )
            }
        }
    }
}

@Composable
private fun RenameDeviceDialog(
    device: DeviceInfo,
    state: AppUiState,
    onDismiss: () -> Unit,
    onRename: (String, String) -> Unit,
) {
    var alias by remember(device.machineId) { mutableStateOf(device.alias.orEmpty()) }
    val busy = state.deviceBusyAction == "rename-device"
    val error = if (alias.isNotEmpty()) validateDeviceAlias(alias) else null
    val count = alias.codePointCount(0, alias.length)
    val placeholder = listOf(device.hostname, device.name)
        .firstNotNullOfOrNull { raw ->
            raw?.trim()?.takeIf { it.isNotEmpty() }?.let { safeDisplayText(it, "") }?.takeIf { it.isNotEmpty() }
        }
        ?: "留空恢复默认名称"

    AppFormDialog(
        title = "重命名设备",
        subtitle = "名称仅用于当前账号的设备列表展示。",
        onDismiss = onDismiss,
        confirmLabel = "保存名称",
        onConfirm = { onRename(device.machineId, alias) },
        busy = busy,
        confirmEnabled = validateDeviceAlias(alias) == null && !busy,
        content = {
            AppTextField(
                value = alias,
                onValueChange = {
                    if (it.codePointCount(0, it.length) <= DEVICE_ALIAS_MAX_CHARS) alias = it
                },
                label = "设备名称",
                placeholder = placeholder,
                supportingText = "$count/$DEVICE_ALIAS_MAX_CHARS · 留空恢复默认名称",
                error = error,
                enabled = !busy,
                leadingIcon = Icons.Outlined.Edit,
            )
            InlineNotice(
                message = "此名称只影响设备列表展示，不修改房间内成员名称，也不会更改设备标识或连接配置。",
                error = false,
            )
            state.deviceActionError?.let { InlineNotice(message = it) }
        },
    )
}
