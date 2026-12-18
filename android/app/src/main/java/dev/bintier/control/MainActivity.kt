package dev.bintier.control

import android.Manifest
import android.app.Activity
import android.content.pm.PackageManager
import android.net.VpnService
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.core.content.ContextCompat
import androidx.core.view.WindowCompat
import androidx.lifecycle.viewmodel.compose.viewModel
import dev.bintier.control.data.ThemeMode
import dev.bintier.control.ui.screens.AuthScreen
import dev.bintier.control.ui.screens.MainShell
import dev.bintier.control.ui.screens.RestoreBlockedScreen
import dev.bintier.control.ui.screens.RestoringScreen
import dev.bintier.control.ui.theme.AppTheme
import dev.bintier.control.ui.theme.BinTierControlTheme

class MainActivity : ComponentActivity() {
    private var activeViewModel: AppViewModel? = null
    private var handledVpnConsentSerial = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        handledVpnConsentSerial = savedInstanceState?.getLong(KEY_VPN_CONSENT_SERIAL) ?: 0L
        enableEdgeToEdge()
        setContent {
            val viewModel: AppViewModel = viewModel()
            activeViewModel = viewModel
            val state by viewModel.uiState.collectAsState()
            val vpnConsentLauncher = rememberLauncherForActivityResult(
                contract = ActivityResultContracts.StartActivityForResult(),
            ) { result ->
                viewModel.onVpnConsentResult(result.resultCode == Activity.RESULT_OK)
            }
            var notificationPermissionRequested by rememberSaveable { mutableStateOf(false) }
            var notificationPermissionEpoch by remember { mutableIntStateOf(0) }
            val notificationPermissionLauncher = rememberLauncherForActivityResult(
                contract = ActivityResultContracts.RequestPermission(),
            ) {
                notificationPermissionEpoch += 1
            }
            val systemDark = isSystemInDarkTheme()
            val dark = when (state.themeMode) {
                ThemeMode.SYSTEM -> systemDark
                ThemeMode.LIGHT -> false
                ThemeMode.DARK -> true
            }

            LaunchedEffect(state.vpnConsentPromptSerial, notificationPermissionEpoch) {
                val serial = state.vpnConsentPromptSerial
                val pendingRoomId = state.pendingVpnConsentRoomId
                val previousHandledSerial = handledVpnConsentSerial
                when (vpnConsentRequestState(
                    promptSerial = serial,
                    pendingRoomId = pendingRoomId,
                    handledSerial = previousHandledSerial,
                )) {
                    VpnConsentRequestState.IDLE -> {
                        handledVpnConsentSerial = 0L
                        return@LaunchedEffect
                    }
                    VpnConsentRequestState.ALREADY_HANDLED -> return@LaunchedEffect
                    VpnConsentRequestState.PROMPT -> Unit
                }
                if (
                    Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                    !notificationPermissionRequested &&
                    ContextCompat.checkSelfPermission(
                        this@MainActivity,
                        Manifest.permission.POST_NOTIFICATIONS,
                    ) != PackageManager.PERMISSION_GRANTED
                ) {
                    notificationPermissionRequested = true
                    notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                    return@LaunchedEffect
                }
                handledVpnConsentSerial = serial
                val consentIntent = runCatching { VpnService.prepare(applicationContext) }.getOrNull()
                if (consentIntent == null) {
                    viewModel.onVpnConsentResult(true)
                } else {
                    vpnConsentLauncher.launch(consentIntent)
                }
            }

            BinTierControlTheme(darkTheme = dark) {
                val view = LocalView.current
                if (!view.isInEditMode) {
                    SideEffect {
                        val window = (view.context as? Activity)?.window ?: return@SideEffect
                        WindowCompat.getInsetsController(window, view).apply {
                            isAppearanceLightStatusBars = !dark
                            isAppearanceLightNavigationBars = !dark
                        }
                    }
                }
                Surface(
                    modifier = Modifier.fillMaxSize(),
                    color = AppTheme.colors.bg,
                ) {
                    when (val gate = state.gate) {
                        GateState.Restoring -> RestoringScreen()
                        is GateState.RestoreBlocked -> RestoreBlockedScreen(
                            message = gate.message,
                            onRetry = viewModel::retryRestore,
                            onClear = viewModel::clearRememberedSession,
                        )
                        is GateState.SignedOut -> AuthScreen(
                            state = state,
                            signedOutNotice = gate.message,
                            onUsernameChange = viewModel::onUsernameChange,
                            onPasswordChange = viewModel::onPasswordChange,
                            onConfirmPasswordChange = viewModel::onConfirmPasswordChange,
                            onSwitchMode = viewModel::switchAuthMode,
                            onToggleRemember = viewModel::toggleRememberLogin,
                            onSubmit = viewModel::submitAuth,
                        )
                        GateState.SignedIn -> MainShell(
                            state = state,
                            viewModel = viewModel,
                        )
                    }
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        activeViewModel?.onAppResumed()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putLong(KEY_VPN_CONSENT_SERIAL, handledVpnConsentSerial)
        super.onSaveInstanceState(outState)
    }

    private companion object {
        const val KEY_VPN_CONSENT_SERIAL = "vpn_consent_serial"
    }
}
