package dev.bintier.control.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Devices
import androidx.compose.material.icons.outlined.Home
import androidx.compose.material.icons.outlined.MeetingRoom
import androidx.compose.material.icons.outlined.People
import androidx.compose.material.icons.outlined.Person
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import dev.bintier.control.AppUiState
import dev.bintier.control.AppViewModel
import dev.bintier.control.MainTab
import dev.bintier.control.SyncStatus
import dev.bintier.control.data.Profile
import dev.bintier.control.data.ThemeMode
import dev.bintier.control.network.TunnelPhase
import dev.bintier.control.network.TunnelUiState
import dev.bintier.control.ui.accountInitials
import dev.bintier.control.ui.components.AppCard
import dev.bintier.control.ui.components.BrandMark
import dev.bintier.control.ui.components.IconTile
import dev.bintier.control.ui.components.KeyValueRow
import dev.bintier.control.ui.components.PageHeader
import dev.bintier.control.ui.components.PillTone
import dev.bintier.control.ui.components.PrimaryButton
import dev.bintier.control.ui.components.SecondaryButton
import dev.bintier.control.ui.components.StatusPill
import dev.bintier.control.ui.theme.AppTheme
import dev.bintier.control.ui.tunnelIsActive
import dev.bintier.control.ui.tunnelStatusDescription
import dev.bintier.control.ui.tunnelStatusLabel

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MainShell(
    state: AppUiState,
    viewModel: AppViewModel,
) {
    val colors = AppTheme.colors
    Scaffold(
        modifier = Modifier.fillMaxSize(),
        containerColor = colors.bg,
        topBar = {
            TopAppBar(
                title = {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        BrandMark(size = 34.dp)
                        Text(
                            text = "BinTierControl",
                            style = MaterialTheme.typography.titleMedium,
                            color = colors.textPrimary,
                        )
                    }
                },
                actions = {
                    IconButton(
                        onClick = { viewModel.selectTab(MainTab.ME) },
                        modifier = Modifier
                            .size(48.dp)
                            .semantics {
                                contentDescription = "打开个人资料"
                                role = Role.Button
                            },
                    ) {
                        Surface(
                            modifier = Modifier.size(36.dp),
                            shape = CircleShape,
                            color = colors.primarySoft,
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                Text(
                                    text = accountInitials(state.profile?.username ?: state.username),
                                    color = colors.onPrimarySoft,
                                    style = MaterialTheme.typography.labelMedium,
                                    fontWeight = FontWeight.Bold,
                                )
                            }
                        }
                    }
                },
                colors = TopAppBarDefaults.topAppBarColors(
                    containerColor = colors.bg,
                    scrolledContainerColor = colors.bg,
                    titleContentColor = colors.textPrimary,
                    actionIconContentColor = colors.textPrimary,
                ),
            )
        },
        bottomBar = {
            NavigationBar(
                containerColor = colors.navContainer,
                tonalElevation = 0.dp,
            ) {
                MainTab.entries.forEach { tab ->
                    val selected = tab == state.activeTab
                    NavigationBarItem(
                        selected = selected,
                        onClick = { viewModel.selectTab(tab) },
                        icon = {
                            Icon(
                                imageVector = tabIcon(tab),
                                contentDescription = null,
                                modifier = Modifier.size(24.dp),
                            )
                        },
                        label = {
                            Text(
                                text = tab.label,
                                style = MaterialTheme.typography.labelSmall,
                                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                            )
                        },
                        alwaysShowLabel = true,
                        colors = NavigationBarItemDefaults.colors(
                            selectedIconColor = colors.onPrimarySoft,
                            selectedTextColor = colors.onPrimarySoft,
                            indicatorColor = colors.navIndicator,
                            unselectedIconColor = colors.muted,
                            unselectedTextColor = colors.muted,
                        ),
                    )
                }
            }
        },
    ) { innerPadding ->
        Box(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding),
        ) {
            when (state.activeTab) {
                MainTab.HOME -> HomeScreen(
                    profile = state.profile,
                    syncStatus = state.syncStatus,
                    network = state.network,
                    onOpenRooms = { viewModel.selectTab(MainTab.ROOMS) },
                    onDisconnect = viewModel::disconnectNetwork,
                )
                MainTab.ROOMS -> if (state.selectedRoomId != null) {
                    RoomDetailScreen(state = state, viewModel = viewModel)
                } else {
                    RoomsScreen(state = state, viewModel = viewModel)
                }
                MainTab.CONTACTS -> ContactsScreen(state = state, viewModel = viewModel)
                MainTab.DEVICES -> DevicesScreen(state = state, viewModel = viewModel)
                MainTab.ME -> ProfileScreen(
                    state = state,
                    onRefresh = viewModel::refreshProfile,
                    onThemeMode = viewModel::setThemeMode,
                    onSignOut = viewModel::signOut,
                )
            }
        }
    }
}

private fun tabIcon(tab: MainTab): ImageVector = when (tab) {
    MainTab.HOME -> Icons.Outlined.Home
    MainTab.ROOMS -> Icons.Outlined.MeetingRoom
    MainTab.CONTACTS -> Icons.Outlined.People
    MainTab.DEVICES -> Icons.Outlined.Devices
    MainTab.ME -> Icons.Outlined.Person
}

@Composable
private fun HomeScreen(
    profile: Profile?,
    syncStatus: SyncStatus,
    network: TunnelUiState,
    onOpenRooms: () -> Unit,
    onDisconnect: () -> Unit,
) {
    val colors = AppTheme.colors
    val active = tunnelIsActive(network)
    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        PageHeader(
            eyebrow = "中心组网",
            title = "概览",
            subtitle = if (active) {
                "当前账号已启动组网，连接状态以本机实际会话为准。"
            } else {
                "账号已验证；进入房间后才会启动 EasyTier 2.7.1 组网。"
            },
        )

        AppCard {
            Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                Row(
                    verticalAlignment = Alignment.Top,
                    horizontalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    IconTile(Icons.Outlined.Shield, size = 48.dp)
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(5.dp),
                    ) {
                        Text(
                            text = tunnelStatusLabel(network),
                            style = MaterialTheme.typography.titleLarge,
                            color = colors.textPrimary,
                        )
                        StatusPill(
                            text = if (active) "组网会话运行中" else "按需启动",
                            tone = when (network.phase) {
                                TunnelPhase.CONNECTED -> PillTone.PRIMARY
                                TunnelPhase.CONNECTING, TunnelPhase.DISCONNECTING -> PillTone.WARN
                                TunnelPhase.ERROR -> PillTone.DANGER
                                TunnelPhase.IDLE -> PillTone.NEUTRAL
                            },
                        )
                        Text(
                            text = tunnelStatusDescription(network),
                            style = MaterialTheme.typography.bodyMedium,
                            color = colors.textSecondary,
                        )
                    }
                }
                PrimaryButton(text = "打开房间", onClick = onOpenRooms)
                if (active) {
                    SecondaryButton(
                        text = if (network.phase == TunnelPhase.DISCONNECTING) "断开中…" else "断开组网",
                        onClick = onDisconnect,
                        enabled = network.phase != TunnelPhase.DISCONNECTING,
                    )
                }
            }
        }

        AppCard {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    text = "当前接入范围",
                    style = MaterialTheme.typography.titleMedium,
                    color = colors.textPrimary,
                )
                KeyValueRow("当前账号", profile?.username?.takeIf { it.isNotBlank() } ?: "正在同步")
                KeyValueRow("账号状态", if (profile != null) "已通过中心校验" else "正在验证")
                KeyValueRow("实时同步", syncStatusLabel(syncStatus))
                KeyValueRow("组网状态", tunnelStatusLabel(network))
                KeyValueRow(
                    "连接房间",
                    if (active) "${network.connectedRoomIds.size} 个可组网房间" else "未启动",
                )
            }
        }

        Text(
            text = "登录、注册、创建或加入房间仅更新中心成员关系，不会自动启动系统 VPN、TUN 或 EasyTier 内核；只有进入房间并确认系统授权后才建立组网。",
            style = MaterialTheme.typography.bodySmall,
            color = colors.muted,
        )
    }
}

internal fun syncStatusLabel(status: SyncStatus): String = when (status) {
    SyncStatus.OFF -> "未启动"
    SyncStatus.CONNECTING -> "正在连接"
    SyncStatus.CONNECTED -> "实时同步已连接"
    SyncStatus.RECONNECTING -> "正在重连"
    SyncStatus.POLLING -> "轮询降级中"
}
