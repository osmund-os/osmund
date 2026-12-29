package dev.obuntu.companion.ui

import android.app.Activity
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat

/** User-selectable appearance matching core/themes/manifest.json. */
enum class OsmundThemeMode(val id: String, val label: String) {
    SYSTEM("system", "System"),
    DARK("dark", "Admiralty Dark"),
    LIGHT("light", "White Cliffs Light");

    companion object {
        fun fromId(id: String): OsmundThemeMode = entries.firstOrNull { it.id == id } ?: SYSTEM
    }
}

/**
 * Semantic colour tokens derived 1:1 from core/themes/manifest.json
 * (osmund-admiralty dark & osmund-dover-chalk light).
 */
@Immutable
data class OsmundPalette(
    val isDark: Boolean,
    val bg: Color,
    val surface: Color,
    val surfaceAlt: Color,
    val border: Color,
    val text: Color,
    val muted: Color,
    val accent: Color,
    val onAccent: Color,
    val navy: Color,
    val info: Color,
    val ok: Color,
    val warn: Color,
    val danger: Color,
    val onDanger: Color
)

/** Admiralty Dark (osmund-admiralty): deep British naval slate + Pantone 186C Scarlet. */
val AdmiraltyDarkPalette = OsmundPalette(
    isDark = true,
    bg = Color(0xFF040B1C),
    surface = Color(0xFF06132E),
    surfaceAlt = Color(0xFF091B42),
    border = Color(0xFF1E3E82),
    text = Color(0xFFF8FAFC),
    muted = Color(0xFF94A3B8),
    accent = Color(0xFFC8102E),
    onAccent = Color(0xFFF8FAFC),
    navy = Color(0xFF012169),
    info = Color(0xFF3B82F6),
    ok = Color(0xFF22C55E),
    warn = Color(0xFFD97706),
    danger = Color(0xFFF87171),
    onDanger = Color(0xFF2B0A0A)
)

/** White Cliffs of Dover Chalk Light (osmund-dover-chalk): warm limestone chalk + Admiralty Ink + Scarlet. */
val WhiteCliffsLightPalette = OsmundPalette(
    isDark = false,
    bg = Color(0xFFF7F5F0),
    surface = Color(0xFFEFECE4),
    surfaceAlt = Color(0xFFFFFFFF),
    border = Color(0xFFD8D2C5),
    text = Color(0xFF0D1B2A),
    muted = Color(0xFF4B5B6B),
    accent = Color(0xFFC8102E),
    onAccent = Color(0xFFF8FAFC),
    navy = Color(0xFF012169),
    info = Color(0xFF2B5F75),
    ok = Color(0xFF2E5E4E),
    warn = Color(0xFF9A6B20),
    danger = Color(0xFFB91C1C),
    onDanger = Color(0xFFFFFFFF)
)

val LocalOsmundPalette = staticCompositionLocalOf { AdmiraltyDarkPalette }

object OsmundTheme {
    val colors: OsmundPalette
        @Composable get() = LocalOsmundPalette.current
}

// Legacy aliases mapped to Admiralty Dark for any non-composable callers.
val ObuntuBg = AdmiraltyDarkPalette.bg
val ObuntuSurface = AdmiraltyDarkPalette.surface
val ObuntuSurfaceAlt = AdmiraltyDarkPalette.surfaceAlt
val ObuntuBorder = AdmiraltyDarkPalette.border
val ObuntuText = AdmiraltyDarkPalette.text
val ObuntuMuted = AdmiraltyDarkPalette.muted
val ObuntuAccent = AdmiraltyDarkPalette.accent
val ObuntuDanger = AdmiraltyDarkPalette.danger
val ObuntuWarn = AdmiraltyDarkPalette.warn
val ObuntuOk = AdmiraltyDarkPalette.ok

private val OsmundDarkScheme = darkColorScheme(
    primary = AdmiraltyDarkPalette.accent,
    onPrimary = AdmiraltyDarkPalette.onAccent,
    secondary = AdmiraltyDarkPalette.info,
    onSecondary = AdmiraltyDarkPalette.text,
    primaryContainer = Color(0xFF5A0B1A),
    onPrimaryContainer = AdmiraltyDarkPalette.text,
    secondaryContainer = AdmiraltyDarkPalette.surfaceAlt,
    onSecondaryContainer = AdmiraltyDarkPalette.text,
    tertiary = AdmiraltyDarkPalette.info,
    surfaceTint = AdmiraltyDarkPalette.surface,
    surfaceContainerLowest = AdmiraltyDarkPalette.bg,
    surfaceContainerLow = AdmiraltyDarkPalette.surface,
    surfaceContainer = AdmiraltyDarkPalette.surface,
    surfaceContainerHigh = AdmiraltyDarkPalette.surfaceAlt,
    surfaceContainerHighest = AdmiraltyDarkPalette.surfaceAlt,
    background = AdmiraltyDarkPalette.bg,
    onBackground = AdmiraltyDarkPalette.text,
    surface = AdmiraltyDarkPalette.surface,
    onSurface = AdmiraltyDarkPalette.text,
    surfaceVariant = AdmiraltyDarkPalette.surfaceAlt,
    onSurfaceVariant = AdmiraltyDarkPalette.muted,
    outline = AdmiraltyDarkPalette.border,
    outlineVariant = Color(0xFF132957),
    error = AdmiraltyDarkPalette.danger,
    onError = AdmiraltyDarkPalette.onDanger
)

private val OsmundLightScheme = lightColorScheme(
    primary = WhiteCliffsLightPalette.accent,
    onPrimary = WhiteCliffsLightPalette.onAccent,
    secondary = WhiteCliffsLightPalette.navy,
    onSecondary = Color(0xFFF8FAFC),
    primaryContainer = Color(0xFFFCE4E8),
    onPrimaryContainer = Color(0xFF5A0816),
    secondaryContainer = Color(0xFFE3E8F2),
    onSecondaryContainer = WhiteCliffsLightPalette.navy,
    tertiary = WhiteCliffsLightPalette.info,
    surfaceTint = WhiteCliffsLightPalette.surface,
    surfaceContainerLowest = WhiteCliffsLightPalette.surfaceAlt,
    surfaceContainerLow = WhiteCliffsLightPalette.bg,
    surfaceContainer = WhiteCliffsLightPalette.surface,
    surfaceContainerHigh = WhiteCliffsLightPalette.surface,
    surfaceContainerHighest = Color(0xFFE6E1D6),
    background = WhiteCliffsLightPalette.bg,
    onBackground = WhiteCliffsLightPalette.text,
    surface = WhiteCliffsLightPalette.surface,
    onSurface = WhiteCliffsLightPalette.text,
    surfaceVariant = WhiteCliffsLightPalette.surfaceAlt,
    onSurfaceVariant = WhiteCliffsLightPalette.muted,
    outline = WhiteCliffsLightPalette.border,
    outlineVariant = Color(0xFFE5E0D5),
    error = WhiteCliffsLightPalette.danger,
    onError = WhiteCliffsLightPalette.onDanger
)

// Compact, readable type tuned for mobile screens.
private val OsmundType = Typography().let { d ->
    d.copy(
        headlineMedium = d.headlineMedium.copy(fontSize = 26.sp, lineHeight = 32.sp),
        headlineSmall = d.headlineSmall.copy(fontSize = 22.sp, lineHeight = 28.sp),
        titleLarge = d.titleLarge.copy(fontSize = 20.sp, lineHeight = 26.sp),
        titleMedium = d.titleMedium.copy(fontSize = 16.sp, lineHeight = 22.sp),
        bodyLarge = d.bodyLarge.copy(fontSize = 16.sp, lineHeight = 22.sp),
        bodyMedium = d.bodyMedium.copy(fontSize = 14.sp, lineHeight = 20.sp),
        bodySmall = d.bodySmall.copy(fontSize = 12.sp, lineHeight = 16.sp)
    )
}

@Composable
fun ObuntuCompanionTheme(
    themeMode: OsmundThemeMode = OsmundThemeMode.SYSTEM,
    content: @Composable () -> Unit
) {
    val useDark = when (themeMode) {
        OsmundThemeMode.SYSTEM -> isSystemInDarkTheme()
        OsmundThemeMode.DARK -> true
        OsmundThemeMode.LIGHT -> false
    }
    val palette = if (useDark) AdmiraltyDarkPalette else WhiteCliffsLightPalette
    val scheme = if (useDark) OsmundDarkScheme else OsmundLightScheme

    val view = LocalView.current
    if (!view.isInEditMode) {
        SideEffect {
            val window = (view.context as? Activity)?.window
            if (window != null) {
                @Suppress("DEPRECATION")
                window.statusBarColor = palette.bg.toArgb()
                @Suppress("DEPRECATION")
                window.navigationBarColor = palette.surface.toArgb()
                val controller = WindowCompat.getInsetsController(window, view)
                controller.isAppearanceLightStatusBars = !useDark
                controller.isAppearanceLightNavigationBars = !useDark
            }
        }
    }

    CompositionLocalProvider(LocalOsmundPalette provides palette) {
        MaterialTheme(colorScheme = scheme, typography = OsmundType) {
            Surface(modifier = Modifier.fillMaxSize(), color = palette.bg, contentColor = palette.text) {
                content()
            }
        }
    }
}

/**
 * Official OSmund vector crest matching core/brand/svg/osmund-logo.svg (100x86 viewBox):
 * severed Chalk/Ink ring + Pantone 186C British Scarlet slash.
 */
@Composable
fun OsmundCrest(
    modifier: Modifier = Modifier,
    size: Dp = 36.dp,
    ringColor: Color = OsmundTheme.colors.text,
    slashColor: Color = OsmundTheme.colors.accent
) {
    Canvas(modifier = modifier.size(width = size, height = size * 0.86f)) {
        val sx = this.size.width / 100f
        val sy = this.size.height / 86f
        val strokeW = 12f * minOf(sx, sy)
        val topLeft = Offset((46f - 29f) * sx, (43f - 29f) * sy)
        val arcSize = Size(58f * sx, 58f * sy)

        // Upper-left to upper-right broken ring arc (166.3° -> 350.6°, sweep 184.3°)
        drawArc(
            color = ringColor,
            startAngle = 166.3f,
            sweepAngle = 184.3f,
            useCenter = false,
            topLeft = topLeft,
            size = arcSize,
            style = Stroke(width = strokeW, cap = StrokeCap.Butt)
        )
        // Lower-right to lower-left broken ring arc (20.9° -> 136.1°, sweep 115.2°)
        drawArc(
            color = ringColor,
            startAngle = 20.9f,
            sweepAngle = 115.2f,
            useCenter = false,
            topLeft = topLeft,
            size = arcSize,
            style = Stroke(width = strokeW, cap = StrokeCap.Butt)
        )
        // Pantone 186C Scarlet diagonal slash
        val slash = Path().apply {
            moveTo(6f * sx, 64f * sy)
            cubicTo(30f * sx, 48f * sy, 58f * sx, 42f * sy, 94f * sx, 44f * sy)
            cubicTo(72f * sx, 54f * sy, 44f * sx, 61f * sy, 14f * sx, 70f * sy)
            close()
        }
        drawPath(path = slash, color = slashColor)
    }
}

/** Compact OSmund crest + wordmark row for headers and onboarding. */
@Composable
fun OsmundWordmark(
    modifier: Modifier = Modifier,
    crestSize: Dp = 28.dp,
    subtitle: String? = null
) {
    Row(
        modifier = modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        OsmundCrest(size = crestSize)
        Text(
            text = "OSmund",
            style = MaterialTheme.typography.titleLarge,
            fontWeight = FontWeight.Bold,
            letterSpacing = 0.4.sp,
            color = OsmundTheme.colors.text
        )
        if (!subtitle.isNullOrBlank()) {
            Text(
                text = subtitle,
                style = MaterialTheme.typography.labelLarge,
                color = OsmundTheme.colors.muted
            )
        }
    }
}
