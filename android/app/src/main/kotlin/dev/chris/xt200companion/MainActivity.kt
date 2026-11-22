package dev.chris.xt200companion

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.getValue
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.chris.xt200companion.ui.XtApp
import dev.chris.xt200companion.ui.theme.XtTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        installSplashScreen()
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        val app = application as XtApplication
        setContent {
            val appearance by app.settings.appearance.collectAsStateWithLifecycle()
            XtTheme(appearance) {
                XtApp(app.cameras, app.settings)
            }
        }
    }
}
