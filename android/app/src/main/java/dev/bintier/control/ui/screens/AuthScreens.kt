package dev.bintier.control.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material.icons.outlined.VisibilityOff
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import dev.bintier.control.AppUiState
import dev.bintier.control.domain.AuthMode
import dev.bintier.control.ui.components.AppCard
import dev.bintier.control.ui.components.BrandMark
import dev.bintier.control.ui.components.InlineNotice
import dev.bintier.control.ui.components.PrimaryButton
import dev.bintier.control.ui.components.SecondaryButton
import dev.bintier.control.ui.theme.AppTheme

@Composable
fun RestoringScreen() {
    val colors = AppTheme.colors
    Surface(modifier = Modifier.fillMaxSize(), color = colors.bg) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .padding(horizontal = 28.dp),
            contentAlignment = Alignment.Center,
        ) {
            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(14.dp),
                modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            ) {
                BrandMark(size = 64.dp)
                Text(
                    text = "BinTierControl",
                    style = MaterialTheme.typography.titleLarge,
                    color = colors.textPrimary,
                )
                Spacer(Modifier.height(4.dp))
                CircularProgressIndicator(color = colors.primary, strokeWidth = 3.dp)
                Text(
                    text = "正在验证登录状态",
                    style = MaterialTheme.typography.titleSmall,
                    color = colors.textPrimary,
                )
                Text(
                    text = "验证完成前不会进入主界面。",
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.textSecondary,
                    textAlign = TextAlign.Center,
                )
            }
        }
    }
}

@Composable
fun RestoreBlockedScreen(
    message: String,
    onRetry: () -> Unit,
    onClear: () -> Unit,
) {
    val colors = AppTheme.colors
    Surface(modifier = Modifier.fillMaxSize(), color = colors.bg) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 22.dp, vertical = 28.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            BrandMark(size = 64.dp)
            Spacer(Modifier.height(18.dp))
            Text(
                text = "暂时无法验证登录状态",
                style = MaterialTheme.typography.headlineMedium,
                color = colors.textPrimary,
                textAlign = TextAlign.Center,
                modifier = Modifier.semantics { heading() },
            )
            Spacer(Modifier.height(8.dp))
            Text(
                text = "验证完成前不会进入主界面。网络恢复后可重试；也可以清除本地登录状态后重新登录。",
                style = MaterialTheme.typography.bodyMedium,
                color = colors.textSecondary,
                textAlign = TextAlign.Center,
            )
            Spacer(Modifier.height(22.dp))
            AppCard {
                Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    InlineNotice(message = message)
                    PrimaryButton(text = "重新验证", onClick = onRetry)
                    SecondaryButton(text = "清除本地登录状态", onClick = onClear)
                }
            }
        }
    }
}

@Composable
fun AuthScreen(
    state: AppUiState,
    signedOutNotice: String?,
    onUsernameChange: (String) -> Unit,
    onPasswordChange: (String) -> Unit,
    onConfirmPasswordChange: (String) -> Unit,
    onSwitchMode: (AuthMode) -> Unit,
    onToggleRemember: () -> Unit,
    onSubmit: () -> Unit,
) {
    val colors = AppTheme.colors
    val focusManager = LocalFocusManager.current
    val isLogin = state.authMode == AuthMode.LOGIN
    val scrollState = rememberScrollState()

    Surface(modifier = Modifier.fillMaxSize(), color = colors.bg) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .imePadding()
                .verticalScroll(scrollState)
                .padding(horizontal = 20.dp, vertical = 22.dp),
            verticalArrangement = Arrangement.spacedBy(18.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                BrandMark(size = 46.dp)
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = "BinTierControl",
                        style = MaterialTheme.typography.titleMedium,
                        color = colors.textPrimary,
                    )
                    Text(
                        text = "Android 客户端 · 中心统一账号",
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.muted,
                    )
                }
            }

            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = if (isLogin) "登录 BinTierControl" else "创建中心账号",
                    style = MaterialTheme.typography.headlineMedium,
                    color = colors.textPrimary,
                    modifier = Modifier.semantics { heading() },
                )
                Text(
                    text = if (isLogin) {
                        "登录后使用中心下发的房间、服务器组与托管配置。"
                    } else {
                        "新账号默认使用普通等级，等级与服务器组范围由中心管理员管理。"
                    },
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.textSecondary,
                )
            }

            if (!signedOutNotice.isNullOrBlank()) {
                InlineNotice(message = signedOutNotice, error = false)
            }

            AppCard {
                Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                    Text(
                        text = if (isLogin) "登录账号" else "注册账号",
                        style = MaterialTheme.typography.titleLarge,
                        color = colors.textPrimary,
                    )
                    AuthModeSwitch(
                        selected = state.authMode,
                        enabled = !state.authSubmitting,
                        onSelect = onSwitchMode,
                    )

                    OutlinedTextField(
                        value = state.username,
                        onValueChange = onUsernameChange,
                        modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp),
                        enabled = !state.authSubmitting,
                        singleLine = true,
                        label = { Text("用户名") },
                        placeholder = { Text("请输入中心账号") },
                        isError = state.authErrors.username != null,
                        supportingText = state.authErrors.username?.let { error -> { Text(error) } },
                        shape = RoundedCornerShape(16.dp),
                        textStyle = MaterialTheme.typography.bodyLarge,
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Text,
                            imeAction = ImeAction.Next,
                        ),
                        keyboardActions = KeyboardActions(
                            onNext = { focusManager.moveFocus(FocusDirection.Down) },
                        ),
                        colors = fieldColors(),
                    )

                    PasswordField(
                        value = state.password,
                        onValueChange = onPasswordChange,
                        label = "密码",
                        placeholder = if (isLogin) "请输入密码" else "请设置 6–128 位密码",
                        error = state.authErrors.password,
                        enabled = !state.authSubmitting,
                        imeAction = if (isLogin) ImeAction.Done else ImeAction.Next,
                        onDone = onSubmit,
                    )

                    if (!isLogin) {
                        PasswordField(
                            value = state.confirmPassword,
                            onValueChange = onConfirmPasswordChange,
                            label = "确认密码",
                            placeholder = "再次输入密码",
                            error = state.authErrors.confirmPassword,
                            enabled = !state.authSubmitting,
                            imeAction = ImeAction.Done,
                            onDone = onSubmit,
                        )
                    }

                    RememberLoginRow(
                        checked = state.rememberLogin,
                        enabled = !state.authSubmitting,
                        registerMode = !isLogin,
                        onToggle = onToggleRemember,
                    )

                    if (state.authError != null) {
                        InlineNotice(message = state.authError)
                    }

                    PrimaryButton(
                        text = if (isLogin) "登录" else "注册并登录",
                        onClick = onSubmit,
                        loading = state.authSubmitting,
                    )
                }
            }

            AppCard(
                contentPadding = androidx.compose.foundation.layout.PaddingValues(16.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.Top,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Surface(
                        modifier = Modifier.size(40.dp),
                        shape = RoundedCornerShape(13.dp),
                        color = colors.primarySoft,
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = Icons.Outlined.Shield,
                                contentDescription = null,
                                tint = colors.onPrimarySoft,
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    }
                    Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
                        Text(
                            text = "仅使用中心托管配置",
                            style = MaterialTheme.typography.titleSmall,
                            color = colors.textPrimary,
                        )
                        Text(
                            text = "不提供手动服务器、对等入口或节点扫描。登录不会自动建立组网连接。",
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.textSecondary,
                        )
                    }
                }
            }

            Text(
                text = if (isLogin) {
                    "登录状态会先经中心校验；未登录时不会进入主界面或建立组网连接。"
                } else {
                    "注册成功后将自动登录；限时等级到期后会自动恢复为普通等级。"
                },
                style = MaterialTheme.typography.bodySmall,
                color = colors.muted,
            )
            Spacer(Modifier.height(8.dp))
        }
    }
}

@Composable
private fun AuthModeSwitch(
    selected: AuthMode,
    enabled: Boolean,
    onSelect: (AuthMode) -> Unit,
) {
    val colors = AppTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(colors.surfaceStrong)
            .padding(4.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        AuthMode.entries.forEach { mode ->
            val active = mode == selected
            Box(
                modifier = Modifier
                    .weight(1f)
                    .heightIn(min = 48.dp)
                    .clip(RoundedCornerShape(11.dp))
                    .background(if (active) colors.surface else Color.Transparent)
                    .selectable(
                        selected = active,
                        enabled = enabled,
                        role = Role.Tab,
                        onClick = { onSelect(mode) },
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = if (mode == AuthMode.LOGIN) "登录" else "注册",
                    style = MaterialTheme.typography.labelLarge,
                    color = if (active) colors.textPrimary else colors.textSecondary,
                    fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                )
            }
        }
    }
}

@Composable
private fun PasswordField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    placeholder: String,
    error: String?,
    enabled: Boolean,
    imeAction: ImeAction,
    onDone: () -> Unit,
) {
    val colors = AppTheme.colors
    val focusManager = LocalFocusManager.current
    var visible by remember { mutableStateOf(false) }
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp),
        enabled = enabled,
        singleLine = true,
        label = { Text(label) },
        placeholder = { Text(placeholder) },
        leadingIcon = { Icon(Icons.Outlined.Lock, contentDescription = null) },
        trailingIcon = {
            IconButton(onClick = { visible = !visible }) {
                Icon(
                    imageVector = if (visible) Icons.Outlined.VisibilityOff else Icons.Outlined.Visibility,
                    contentDescription = if (visible) "隐藏密码" else "显示密码",
                )
            }
        },
        visualTransformation = if (visible) VisualTransformation.None else PasswordVisualTransformation(),
        isError = error != null,
        supportingText = error?.let { message -> { Text(message) } },
        shape = RoundedCornerShape(16.dp),
        textStyle = MaterialTheme.typography.bodyLarge,
        keyboardOptions = KeyboardOptions(
            keyboardType = KeyboardType.Password,
            imeAction = imeAction,
        ),
        keyboardActions = KeyboardActions(
            onNext = { focusManager.moveFocus(FocusDirection.Down) },
            onDone = { onDone() },
        ),
        colors = fieldColors(),
    )
}

@Composable
private fun fieldColors() = OutlinedTextFieldDefaults.colors(
    focusedBorderColor = AppTheme.colors.primary,
    unfocusedBorderColor = AppTheme.colors.lineStrong,
    disabledBorderColor = AppTheme.colors.line,
    focusedLabelColor = AppTheme.colors.primary,
    unfocusedLabelColor = AppTheme.colors.textSecondary,
    cursorColor = AppTheme.colors.primary,
    focusedTextColor = AppTheme.colors.textPrimary,
    unfocusedTextColor = AppTheme.colors.textPrimary,
    disabledTextColor = AppTheme.colors.muted,
    focusedContainerColor = AppTheme.colors.surface,
    unfocusedContainerColor = AppTheme.colors.surface,
    disabledContainerColor = AppTheme.colors.surfaceSoft,
    errorBorderColor = AppTheme.colors.danger,
    errorLabelColor = AppTheme.colors.danger,
    errorCursorColor = AppTheme.colors.danger,
    errorContainerColor = AppTheme.colors.surface,
    errorSupportingTextColor = AppTheme.colors.danger,
)

@Composable
private fun RememberLoginRow(
    checked: Boolean,
    enabled: Boolean,
    registerMode: Boolean,
    onToggle: () -> Unit,
) {
    val colors = AppTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 56.dp)
            .clip(RoundedCornerShape(14.dp))
            .background(colors.surfaceSoft)
            .toggleable(
                value = checked,
                enabled = enabled,
                role = Role.Switch,
                onValueChange = { onToggle() },
            )
            .padding(horizontal = 14.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                text = if (registerMode) "注册后记住登录状态" else "记住登录状态并自动登录",
                style = MaterialTheme.typography.titleSmall,
                color = colors.textPrimary,
            )
            Text(
                text = "仅保存加密会话令牌，不保存密码",
                style = MaterialTheme.typography.bodySmall,
                color = colors.textSecondary,
            )
        }
        Switch(
            checked = checked,
            onCheckedChange = null,
            enabled = enabled,
        )
    }
}
