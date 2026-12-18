package dev.bintier.control.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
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
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Dns
import androidx.compose.material.icons.automirrored.outlined.Logout
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.bintier.control.AppUiState
import dev.bintier.control.BuildConfig
import dev.bintier.control.data.Profile
import dev.bintier.control.data.ServerGroup
import dev.bintier.control.data.ThemeMode
import dev.bintier.control.ui.accountInitials
import dev.bintier.control.ui.components.AppCard
import dev.bintier.control.ui.components.IconTile
import dev.bintier.control.ui.components.InlineNotice
import dev.bintier.control.ui.components.KeyValueRow
import dev.bintier.control.ui.components.LoadingStateCard
import dev.bintier.control.ui.components.MetricTile
import dev.bintier.control.ui.components.PageHeader
import dev.bintier.control.ui.components.PillTone
import dev.bintier.control.ui.components.PrimaryButton
import dev.bintier.control.ui.components.SecondaryButton
import dev.bintier.control.ui.components.StatusPill
import dev.bintier.control.ui.limitSourceLabel
import dev.bintier.control.ui.serverGroupScopeLabel
import dev.bintier.control.ui.tierExpiryLabel
import dev.bintier.control.ui.tierRateRows
import dev.bintier.control.ui.theme.AppTheme

@Composable
fun ProfileScreen(
    state: AppUiState,
    onRefresh: () -> Unit,
    onThemeMode: (ThemeMode) -> Unit,
    onSignOut: () -> Unit,
) {
    val colors = AppTheme.colors
    var confirmLogout by remember { mutableStateOf(false) }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        PageHeader(
            eyebrow = "账号中心",
            title = "我",
            subtitle = "账号身份、等级权益与可用服务器组由中心统一维护。",
        )

        if (state.profileError != null) {
            InlineNotice(
                message = state.profileError,
                actionLabel = "重试",
                onAction = onRefresh,
            )
        }

        val profile = state.profile
        if (profile == null) {
            if (state.profileLoading) {
                LoadingStateCard("正在同步个人资料与等级权益")
            } else if (state.profileError == null) {
                LoadingStateCard("等待中心资料")
            } else {
                AppCard {
                    Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                        Text(
                            text = "个人资料暂时不可用",
                            style = MaterialTheme.typography.titleMedium,
                            color = colors.textPrimary,
                        )
                        Text(
                            text = "请检查网络连接后重试。资料同步完成前不会展示任何估算值或缓存统计数据。",
                            style = MaterialTheme.typography.bodyMedium,
                            color = colors.textSecondary,
                        )
                        PrimaryButton(text = "重新加载", onClick = onRefresh)
                    }
                }
            }
        } else {
            ProfileIdentityCard(profile)
            ProfileMetrics(profile)
            ProfileTierCard(profile)
            ServerGroupsCard(profile.serverGroups, profile.tier.allowAllServerGroups)
            SyncAndAppearanceCard(
                syncLabel = syncStatusLabel(state.syncStatus),
                themeMode = state.themeMode,
                onThemeMode = onThemeMode,
            )

            SecondaryButton(
                text = "刷新资料",
                onClick = onRefresh,
                icon = Icons.Outlined.Refresh,
            )

            OutlinedButton(
                onClick = { confirmLogout = true },
                enabled = !state.logoutBusy,
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 52.dp),
                shape = RoundedCornerShape(16.dp),
                border = BorderStroke(1.dp, colors.danger.copy(alpha = 0.45f)),
                colors = ButtonDefaults.outlinedButtonColors(contentColor = colors.danger),
                contentPadding = PaddingValues(horizontal = 16.dp, vertical = 10.dp),
            ) {
                Icon(Icons.AutoMirrored.Outlined.Logout, contentDescription = null, modifier = Modifier.size(19.dp))
                Spacer(Modifier.width(8.dp))
                Text(
                    text = if (state.logoutBusy) "正在退出…" else "退出登录",
                    style = MaterialTheme.typography.labelLarge,
                )
            }

            Text(
                text = "版本 ${BuildConfig.APP_VERSION} · 中心地址在构建时固定，不在界面显示或修改。会话令牌使用 Android Keystore 加密存储。",
                style = MaterialTheme.typography.bodySmall,
                color = colors.muted,
            )
        }
        Spacer(Modifier.height(8.dp))
    }

    if (confirmLogout) {
        AlertDialog(
            onDismissRequest = { if (!state.logoutBusy) confirmLogout = false },
            containerColor = colors.surface,
            titleContentColor = colors.textPrimary,
            textContentColor = colors.textSecondary,
            title = { Text("退出登录") },
            text = { Text("退出后将断开当前组网、清除本机保存的登录凭证并返回登录页。") },
            confirmButton = {
                TextButton(
                    onClick = {
                        confirmLogout = false
                        onSignOut()
                    },
                    enabled = !state.logoutBusy,
                    modifier = Modifier.heightIn(min = 48.dp),
                ) {
                    Text("退出登录", color = colors.danger, fontWeight = FontWeight.SemiBold)
                }
            },
            dismissButton = {
                TextButton(
                    onClick = { confirmLogout = false },
                    enabled = !state.logoutBusy,
                    modifier = Modifier.heightIn(min = 48.dp),
                ) {
                    Text("取消", color = colors.textPrimary)
                }
            },
        )
    }
}

@Composable
private fun ProfileIdentityCard(profile: Profile) {
    val colors = AppTheme.colors
    val username = profile.username.ifBlank { "未命名账号" }
    AppCard {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Surface(
                modifier = Modifier.size(60.dp),
                shape = CircleShape,
                color = colors.primarySoft,
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Text(
                        text = accountInitials(username),
                        color = colors.onPrimarySoft,
                        style = MaterialTheme.typography.titleLarge,
                        fontWeight = FontWeight.Bold,
                    )
                }
            }
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                Text(
                    text = username,
                    style = MaterialTheme.typography.titleLarge,
                    color = colors.textPrimary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                StatusPill(
                    text = if (profile.isAdmin) "管理员账号" else "普通账号",
                    tone = if (profile.isAdmin) PillTone.PRIMARY else PillTone.NEUTRAL,
                )
                Text(
                    text = "注册时间：${profile.registeredAt?.takeIf { it.isNotBlank() } ?: "中心未记录"}",
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.textSecondary,
                )
            }
        }
        Spacer(Modifier.height(14.dp))
        HorizontalDivider(color = colors.line)
        Spacer(Modifier.height(14.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(modifier = Modifier.weight(0.48f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                Text(
                    text = "当前等级",
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.muted,
                )
                Text(
                    text = profile.tier.name.ifBlank { "普通" },
                    style = MaterialTheme.typography.titleLarge,
                    color = colors.textPrimary,
                )
            }
            Column(
                modifier = Modifier.weight(0.52f),
                horizontalAlignment = Alignment.End,
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                Text(
                    text = "等级有效期",
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.muted,
                )
                Text(
                    text = tierExpiryLabel(profile.tierExpiresAt),
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.textSecondary,
                    textAlign = TextAlign.End,
                )
            }
        }
    }
}

@Composable
private fun ProfileMetrics(profile: Profile) {
    val colors = AppTheme.colors
    val metrics = listOf(
        ProfileMetric("已创建房间", profile.ownedRooms.toString()),
        ProfileMetric("房间上限", profile.effectiveMaxOwnedRooms.toString()),
        ProfileMetric("剩余可创建", profile.roomRemaining.toString()),
    )
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
            val useTwoColumns = maxWidth < 360.dp || LocalDensity.current.fontScale > 1.15f
            if (useTwoColumns) {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        metrics.take(2).forEach { metric ->
                            MetricTile(
                                label = metric.label,
                                value = metric.value,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        MetricTile(
                            label = metrics[2].label,
                            value = metrics[2].value,
                            modifier = Modifier.weight(1f),
                        )
                        Spacer(Modifier.weight(1f))
                    }
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    metrics.forEach { metric ->
                        MetricTile(
                            label = metric.label,
                            value = metric.value,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }
        }
        Text(
            text = "房间上限来源：${limitSourceLabel(profile.roomLimitSource)}",
            style = MaterialTheme.typography.bodySmall,
            color = colors.muted,
        )
    }
}

private data class ProfileMetric(val label: String, val value: String)

@Composable
private fun ProfileTierCard(profile: Profile) {
    val colors = AppTheme.colors
    val tier = profile.tier
    val rateRows = tierRateRows(tier)
    AppCard {
        Row(
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(13.dp),
        ) {
            IconTile(Icons.Outlined.Shield, size = 46.dp)
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    text = "等级权益",
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.primaryStrong,
                )
                Text(
                    text = tier.name.ifBlank { "普通" },
                    style = MaterialTheme.typography.titleLarge,
                    color = colors.textPrimary,
                )
                Text(
                    text = tier.description.ifBlank { "当前账号由中心默认等级管理。" },
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.textSecondary,
                )
            }
        }
        Spacer(Modifier.height(14.dp))
        HorizontalDivider(color = colors.line)
        Spacer(Modifier.height(14.dp))
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            KeyValueRow("单房成员上限", "${tier.maxRoomMembers} 人")
            KeyValueRow(
                "服务器组范围",
                serverGroupScopeLabel(tier.allowAllServerGroups, profile.serverGroups.size),
            )
            KeyValueRow("等级有效期", tierExpiryLabel(profile.tierExpiresAt))
            rateRows.forEach { (label, value) -> KeyValueRow(label, value) }
            if (rateRows.isEmpty()) {
                KeyValueRow("速率与流量", "无附加额度限制")
            }
        }
        Spacer(Modifier.height(14.dp))
        InlineNotice(
            message = "等级由中心管理员调整。限时等级到期后会自动恢复为普通等级，已有房间与绑定不会被删除。",
            error = false,
        )
    }
}

@Composable
private fun ServerGroupsCard(groups: List<ServerGroup>, allowAll: Boolean) {
    val colors = AppTheme.colors
    AppCard {
        Row(
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(13.dp),
        ) {
            IconTile(Icons.Outlined.Dns, size = 46.dp)
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    text = "组网范围",
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.primaryStrong,
                )
                Text(
                    text = "可用服务器组",
                    style = MaterialTheme.typography.titleLarge,
                    color = colors.textPrimary,
                )
                Text(
                    text = if (allowAll) {
                        "当前等级允许使用全部可用服务器组；创建或加入房间时仍以中心实时校验为准。"
                    } else {
                        "仅可选择当前等级明确授权且可用的服务器组。"
                    },
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.textSecondary,
                )
            }
        }
        Spacer(Modifier.height(14.dp))
        if (groups.isEmpty()) {
            Surface(
                modifier = Modifier.fillMaxWidth(),
                color = colors.surfaceSoft,
                shape = RoundedCornerShape(16.dp),
            ) {
                Row(
                    modifier = Modifier.padding(14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Icon(
                        Icons.Outlined.Dns,
                        contentDescription = null,
                        tint = colors.muted,
                        modifier = Modifier.size(21.dp),
                    )
                    Text(
                        text = "当前等级尚未授权可用服务器组，请联系中心管理员。",
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.textSecondary,
                    )
                }
            }
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                groups.forEachIndexed { index, group ->
                    ServerGroupRow(group)
                    if (index != groups.lastIndex) {
                        HorizontalDivider(color = colors.line)
                    }
                }
            }
        }
    }
}

@Composable
private fun ServerGroupRow(group: ServerGroup) {
    val colors = AppTheme.colors
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(11.dp),
    ) {
        IconTile(Icons.Outlined.Dns, size = 38.dp)
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                text = group.name.ifBlank { "未命名服务器组" },
                style = MaterialTheme.typography.titleSmall,
                color = colors.textPrimary,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = group.description.ifBlank { "中心托管服务器组" },
                style = MaterialTheme.typography.bodySmall,
                color = colors.textSecondary,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        StatusPill(
            text = if (group.available) "${group.enabledNodeCount} 个节点可用" else "暂不可用",
            tone = if (group.available) PillTone.PRIMARY else PillTone.NEUTRAL,
        )
    }
}

@Composable
private fun SyncAndAppearanceCard(
    syncLabel: String,
    themeMode: ThemeMode,
    onThemeMode: (ThemeMode) -> Unit,
) {
    val colors = AppTheme.colors
    AppCard {
        Text(
            text = "同步与外观",
            style = MaterialTheme.typography.titleLarge,
            color = colors.textPrimary,
        )
        Spacer(Modifier.height(12.dp))
        KeyValueRow("中心实时同步", syncLabel)
        Spacer(Modifier.height(4.dp))
        Text(
            text = "SSE 不可用时自动切换为轮询；同步事件数据不会进入界面、日志或通知。",
            style = MaterialTheme.typography.bodySmall,
            color = colors.textSecondary,
        )
        Spacer(Modifier.height(14.dp))
        HorizontalDivider(color = colors.line)
        Spacer(Modifier.height(14.dp))
        Text(
            text = "外观",
            style = MaterialTheme.typography.titleSmall,
            color = colors.textPrimary,
        )
        Text(
            text = "浅色、深色与跟随系统使用同一套语义颜色。",
            style = MaterialTheme.typography.bodySmall,
            color = colors.textSecondary,
        )
        Spacer(Modifier.height(10.dp))
        ThemeModeSelector(selected = themeMode, onSelect = onThemeMode)
    }
}

@Composable
private fun ThemeModeSelector(
    selected: ThemeMode,
    onSelect: (ThemeMode) -> Unit,
) {
    val colors = AppTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(colors.surfaceStrong)
            .padding(4.dp)
            .selectableGroup(),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        ThemeMode.entries.forEach { mode ->
            val active = mode == selected
            Box(
                modifier = Modifier
                    .weight(1f)
                    .heightIn(min = 48.dp)
                    .clip(RoundedCornerShape(11.dp))
                    .background(if (active) colors.surface else Color.Transparent)
                    .selectable(
                        selected = active,
                        role = Role.Tab,
                        onClick = { onSelect(mode) },
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = when (mode) {
                        ThemeMode.SYSTEM -> "跟随系统"
                        ThemeMode.LIGHT -> "浅色"
                        ThemeMode.DARK -> "深色"
                    },
                    style = MaterialTheme.typography.labelMedium,
                    color = if (active) colors.textPrimary else colors.textSecondary,
                    fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                )
            }
        }
    }
}
