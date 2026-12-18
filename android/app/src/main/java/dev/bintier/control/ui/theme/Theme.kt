package dev.bintier.control.ui.theme

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Immutable
data class AppColors(
    val bg: Color,
    val surface: Color,
    val surfaceSoft: Color,
    val surfaceStrong: Color,
    val textPrimary: Color,
    val textSecondary: Color,
    val muted: Color,
    val line: Color,
    val lineStrong: Color,
    val primary: Color,
    val primaryStrong: Color,
    val onPrimary: Color,
    val primarySoft: Color,
    val onPrimarySoft: Color,
    val danger: Color,
    val dangerSoft: Color,
    val warn: Color,
    val warnSoft: Color,
    val navContainer: Color,
    val navIndicator: Color,
)

private val LightColors = AppColors(
    bg = Color(0xFFF1F4FA),
    surface = Color(0xFFFFFFFF),
    surfaceSoft = Color(0xFFF6F8FC),
    surfaceStrong = Color(0xFFEDF1F8),
    textPrimary = Color(0xFF1B2230),
    textSecondary = Color(0xFF465166),
    muted = Color(0xFF5F6B7E),
    line = Color(0xFFE0E6F0),
    lineStrong = Color(0xFFD5DCEA),
    primary = Color(0xFF4E66D8),
    primaryStrong = Color(0xFF3F58C8),
    onPrimary = Color(0xFFFFFFFF),
    primarySoft = Color(0xFFE4EAFF),
    onPrimarySoft = Color(0xFF2A4291),
    danger = Color(0xFFAD3340),
    dangerSoft = Color(0xFFFCE8EB),
    warn = Color(0xFF8F560F),
    warnSoft = Color(0xFFFFF1DC),
    navContainer = Color(0xFFFAFBFE),
    navIndicator = Color(0xFFE1E8FF),
)

private val DarkColors = AppColors(
    bg = Color(0xFF0F131C),
    surface = Color(0xFF171D29),
    surfaceSoft = Color(0xFF1C2332),
    surfaceStrong = Color(0xFF222B3D),
    textPrimary = Color(0xFFF0F4FC),
    textSecondary = Color(0xFFC3CCE0),
    muted = Color(0xFFA8B4C8),
    line = Color(0xFF273145),
    lineStrong = Color(0xFF34415A),
    primary = Color(0xFF8EA4FF),
    primaryStrong = Color(0xFFA5B7FF),
    onPrimary = Color(0xFF13245C),
    primarySoft = Color(0xFF273564),
    onPrimarySoft = Color(0xFFC2CEFF),
    danger = Color(0xFFF08A94),
    dangerSoft = Color(0xFF3F252C),
    warn = Color(0xFFE2AD68),
    warnSoft = Color(0xFF3A2C1B),
    navContainer = Color(0xFF141A26),
    navIndicator = Color(0xFF263566),
)

val LocalAppColors = staticCompositionLocalOf { LightColors }

object AppTheme {
    val colors: AppColors
        @Composable
        @ReadOnlyComposable
        get() = LocalAppColors.current
}

private val LightScheme = lightColorScheme(
    primary = LightColors.primary,
    onPrimary = LightColors.onPrimary,
    primaryContainer = LightColors.primarySoft,
    onPrimaryContainer = LightColors.onPrimarySoft,
    background = LightColors.bg,
    onBackground = LightColors.textPrimary,
    surface = LightColors.surface,
    onSurface = LightColors.textPrimary,
    surfaceVariant = LightColors.surfaceStrong,
    onSurfaceVariant = LightColors.textSecondary,
    outline = LightColors.muted,
    outlineVariant = LightColors.lineStrong,
    error = LightColors.danger,
    onError = Color.White,
    errorContainer = LightColors.dangerSoft,
    onErrorContainer = LightColors.danger,
)

private val DarkScheme = darkColorScheme(
    primary = DarkColors.primary,
    onPrimary = DarkColors.onPrimary,
    primaryContainer = DarkColors.primarySoft,
    onPrimaryContainer = DarkColors.onPrimarySoft,
    background = DarkColors.bg,
    onBackground = DarkColors.textPrimary,
    surface = DarkColors.surface,
    onSurface = DarkColors.textPrimary,
    surfaceVariant = DarkColors.surfaceStrong,
    onSurfaceVariant = DarkColors.textSecondary,
    outline = DarkColors.muted,
    outlineVariant = DarkColors.lineStrong,
    error = DarkColors.danger,
    onError = Color(0xFF3A0A10),
    errorContainer = DarkColors.dangerSoft,
    onErrorContainer = DarkColors.danger,
)

private val AppShapes = Shapes(
    small = RoundedCornerShape(12.dp),
    medium = RoundedCornerShape(16.dp),
    large = RoundedCornerShape(20.dp),
    extraLarge = RoundedCornerShape(24.dp),
)

private val AppTypography = Typography(
    displaySmall = TextStyle(fontSize = 30.sp, lineHeight = 38.sp, fontWeight = FontWeight.Bold, letterSpacing = (-0.4).sp),
    headlineMedium = TextStyle(fontSize = 26.sp, lineHeight = 34.sp, fontWeight = FontWeight.Bold, letterSpacing = (-0.2).sp),
    titleLarge = TextStyle(fontSize = 22.sp, lineHeight = 30.sp, fontWeight = FontWeight.Bold),
    titleMedium = TextStyle(fontSize = 17.sp, lineHeight = 24.sp, fontWeight = FontWeight.SemiBold),
    titleSmall = TextStyle(fontSize = 15.sp, lineHeight = 22.sp, fontWeight = FontWeight.SemiBold),
    bodyLarge = TextStyle(fontSize = 16.sp, lineHeight = 24.sp),
    bodyMedium = TextStyle(fontSize = 15.sp, lineHeight = 22.sp),
    bodySmall = TextStyle(fontSize = 13.sp, lineHeight = 19.sp),
    labelLarge = TextStyle(fontSize = 15.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold),
    labelMedium = TextStyle(fontSize = 13.sp, lineHeight = 18.sp, fontWeight = FontWeight.Medium),
    labelSmall = TextStyle(fontSize = 12.sp, lineHeight = 17.sp, fontWeight = FontWeight.Medium),
)

@Composable
fun BinTierControlTheme(
    darkTheme: Boolean,
    content: @Composable () -> Unit,
) {
    CompositionLocalProvider(LocalAppColors provides if (darkTheme) DarkColors else LightColors) {
        MaterialTheme(
            colorScheme = if (darkTheme) DarkScheme else LightScheme,
            typography = AppTypography,
            shapes = AppShapes,
            content = content,
        )
    }
}
