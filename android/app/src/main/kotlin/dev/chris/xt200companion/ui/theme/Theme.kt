package dev.chris.xt200companion.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialExpressiveTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalInspectionMode

/** Fallback palette (previews, screenshot tests): a cool slate with a warm accent. */
private val LightFallback = lightColorScheme(
    primary = Color(0xFF3A5F85),
    secondary = Color(0xFF8A5A2B),
    tertiary = Color(0xFF6B5E99),
)
private val DarkFallback = darkColorScheme(
    primary = Color(0xFFA2C9F2),
    secondary = Color(0xFFF2BD8A),
    tertiary = Color(0xFFCDBEFF),
)

/** Material 3 Expressive: dynamic colour from the wallpaper and the expressive motion scheme. */
@Composable
fun XtTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val context = LocalContext.current
    val colors = when {
        LocalInspectionMode.current -> if (dark) DarkFallback else LightFallback
        dark -> dynamicDarkColorScheme(context)
        else -> dynamicLightColorScheme(context)
    }
    MaterialExpressiveTheme(
        colorScheme = colors,
        motionScheme = MotionScheme.expressive(),
        content = content,
    )
}
