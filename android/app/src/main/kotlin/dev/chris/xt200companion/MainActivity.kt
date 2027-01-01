package dev.chris.xt200companion

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.chris.xt200companion.data.AppIcon
import dev.chris.xt200companion.ui.RefreshRate
import dev.chris.xt200companion.ui.XtApp
import dev.chris.xt200companion.ui.theme.XtTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        installSplashScreen()
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        val app = application as XtApplication
        val refreshRate = RefreshRate(this).also { lifecycle.addObserver(it) }
        setContent {
            val appearance by app.settings.appearance.collectAsStateWithLifecycle()
            LaunchedEffect(appearance.smoothMotion) { refreshRate.smooth = appearance.smoothMotion }
            XtTheme(appearance) {
                XtApp(app.cameras, app.settings)
            }
        }
    }

    override fun onStop() {
        super.onStop()
        AppIcon.applyOnLeaving(this, (application as XtApplication).settings.icon.value)
    }
}
