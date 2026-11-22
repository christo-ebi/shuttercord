package dev.chris.xt200companion.ui.theme

import android.app.Activity
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalInspectionMode
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import com.materialkolor.dynamiccolor.MaterialDynamicColors
import com.materialkolor.hct.Hct
import com.materialkolor.scheme.DynamicScheme
import com.materialkolor.scheme.SchemeTonalSpot
import dev.chris.xt200companion.R
import dev.chris.xt200companion.data.Appearance
import dev.chris.xt200companion.data.ColorSource
import dev.chris.xt200companion.data.ThemeMode

val Poppins = FontFamily(
    Font(R.font.poppins_regular, FontWeight.Normal),
    Font(R.font.poppins_medium, FontWeight.Medium),
    Font(R.font.poppins_semibold, FontWeight.SemiBold),
    Font(R.font.poppins_semibold, FontWeight.Bold),
)

private val AppTypography = Typography(Poppins)

/** Light, dark, or dark on true black. */
enum class Brightness { Light, Dark, Black }

@Composable
fun Appearance.brightness(): Brightness {
    val systemDark = isSystemInDarkTheme()
    return when (mode) {
        ThemeMode.Light -> Brightness.Light
        ThemeMode.Dark -> Brightness.Dark
        ThemeMode.Black -> Brightness.Black
        ThemeMode.System -> when {
            !systemDark -> Brightness.Light
            blackWhenDark -> Brightness.Black
            else -> Brightness.Dark
        }
    }
}

/** A Material 3 colour scheme from one seed colour (Material Color Utilities, tonal spot). */
fun schemeFromSeed(seed: Int, dark: Boolean): ColorScheme {
    val s: DynamicScheme = SchemeTonalSpot(Hct.fromInt(seed), dark, 0.0)
    val c = MaterialDynamicColors()
    fun d(f: () -> com.materialkolor.dynamiccolor.DynamicColor) = Color(f().getArgb(s))
    val base = if (dark) darkColorScheme() else lightColorScheme()
    return base.copy(
        primary = d(c::primary), onPrimary = d(c::onPrimary),
        primaryContainer = d(c::primaryContainer), onPrimaryContainer = d(c::onPrimaryContainer),
        inversePrimary = d(c::inversePrimary),
        secondary = d(c::secondary), onSecondary = d(c::onSecondary),
        secondaryContainer = d(c::secondaryContainer), onSecondaryContainer = d(c::onSecondaryContainer),
        tertiary = d(c::tertiary), onTertiary = d(c::onTertiary),
        tertiaryContainer = d(c::tertiaryContainer), onTertiaryContainer = d(c::onTertiaryContainer),
        background = d(c::background), onBackground = d(c::onBackground),
        surface = d(c::surface), onSurface = d(c::onSurface),
        surfaceVariant = d(c::surfaceVariant), onSurfaceVariant = d(c::onSurfaceVariant),
        surfaceTint = d(c::surfaceTint),
        inverseSurface = d(c::inverseSurface), inverseOnSurface = d(c::inverseOnSurface),
        error = d(c::error), onError = d(c::onError),
        errorContainer = d(c::errorContainer), onErrorContainer = d(c::onErrorContainer),
        outline = d(c::outline), outlineVariant = d(c::outlineVariant), scrim = d(c::scrim),
        surfaceBright = d(c::surfaceBright), surfaceDim = d(c::surfaceDim),
        surfaceContainer = d(c::surfaceContainer),
        surfaceContainerHigh = d(c::surfaceContainerHigh),
        surfaceContainerHighest = d(c::surfaceContainerHighest),
        surfaceContainerLow = d(c::surfaceContainerLow),
        surfaceContainerLowest = d(c::surfaceContainerLowest),
        primaryFixed = d(c::primaryFixed), primaryFixedDim = d(c::primaryFixedDim),
        onPrimaryFixed = d(c::onPrimaryFixed), onPrimaryFixedVariant = d(c::onPrimaryFixedVariant),
        secondaryFixed = d(c::secondaryFixed), secondaryFixedDim = d(c::secondaryFixedDim),
        onSecondaryFixed = d(c::onSecondaryFixed), onSecondaryFixedVariant = d(c::onSecondaryFixedVariant),
        tertiaryFixed = d(c::tertiaryFixed), tertiaryFixedDim = d(c::tertiaryFixedDim),
        onTertiaryFixed = d(c::onTertiaryFixed), onTertiaryFixedVariant = d(c::onTertiaryFixedVariant),
    )
}

/** Dark scheme on true black, for OLED screens: surfaces go black, containers keep a hint of their tint. */
fun ColorScheme.onBlack(): ColorScheme {
    fun dim(c: Color, keep: Float) = lerp(Color.Black, c, keep)
    return copy(
        background = Color.Black,
        surface = Color.Black,
        surfaceDim = Color.Black,
        surfaceContainerLowest = Color.Black,
        surfaceContainerLow = dim(surfaceContainerLow, 0.45f),
        surfaceContainer = dim(surfaceContainer, 0.55f),
        surfaceContainerHigh = dim(surfaceContainerHigh, 0.65f),
        surfaceContainerHighest = dim(surfaceContainerHighest, 0.75f),
        surfaceBright = dim(surfaceBright, 0.8f),
    )
}

/** Every colour eases to its new value, so a new theme colour or mode cross-fades. */
@Composable
private fun ColorScheme.animated(): ColorScheme {
    val spec = tween<Color>(600)
    @Composable fun a(c: Color) = animateColorAsState(c, spec, label = "scheme").value
    return copy(
        primary = a(primary), onPrimary = a(onPrimary),
        primaryContainer = a(primaryContainer), onPrimaryContainer = a(onPrimaryContainer),
        inversePrimary = a(inversePrimary),
        secondary = a(secondary), onSecondary = a(onSecondary),
        secondaryContainer = a(secondaryContainer), onSecondaryContainer = a(onSecondaryContainer),
        tertiary = a(tertiary), onTertiary = a(onTertiary),
        tertiaryContainer = a(tertiaryContainer), onTertiaryContainer = a(onTertiaryContainer),
        background = a(background), onBackground = a(onBackground),
        surface = a(surface), onSurface = a(onSurface),
        surfaceVariant = a(surfaceVariant), onSurfaceVariant = a(onSurfaceVariant),
        surfaceTint = a(surfaceTint),
        inverseSurface = a(inverseSurface), inverseOnSurface = a(inverseOnSurface),
        error = a(error), onError = a(onError),
        errorContainer = a(errorContainer), onErrorContainer = a(onErrorContainer),
        outline = a(outline), outlineVariant = a(outlineVariant),
        surfaceBright = a(surfaceBright), surfaceDim = a(surfaceDim),
        surfaceContainer = a(surfaceContainer),
        surfaceContainerHigh = a(surfaceContainerHigh),
        surfaceContainerHighest = a(surfaceContainerHighest),
        surfaceContainerLow = a(surfaceContainerLow),
        surfaceContainerLowest = a(surfaceContainerLowest),
    )
}

/**
 * Material 3 Expressive with the app's appearance: light / dark / black, and colours
 * from the latest photo, the wallpaper, or a preset. Status and navigation bar icons
 * follow the brightness.
 */
@Composable
fun XtTheme(appearance: Appearance = Appearance(), content: @Composable () -> Unit) {
    val context = LocalContext.current
    val brightness = appearance.brightness()
    val dark = brightness != Brightness.Light
    val inspection = LocalInspectionMode.current
    val target = remember(appearance.source, appearance.seed, dark, inspection) {
        when {
            appearance.source == ColorSource.Wallpaper && !inspection ->
                if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
            else -> schemeFromSeed(appearance.seed, dark)
        }
    }
    val scheme = (if (brightness == Brightness.Black) target.onBlack() else target).animated()

    val activity = context as? Activity
    if (activity is ComponentActivity) {
        DisposableEffect(dark) {
            val bars = if (dark) {
                SystemBarStyle.dark(android.graphics.Color.TRANSPARENT)
            } else {
                SystemBarStyle.light(android.graphics.Color.TRANSPARENT, android.graphics.Color.TRANSPARENT)
            }
            activity.enableEdgeToEdge(statusBarStyle = bars, navigationBarStyle = bars)
            onDispose {}
        }
    }

    MaterialExpressiveTheme(
        colorScheme = scheme,
        motionScheme = MotionScheme.expressive(),
        typography = AppTypography,
        content = content,
    )
}
