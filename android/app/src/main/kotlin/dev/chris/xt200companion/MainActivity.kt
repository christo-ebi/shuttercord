package dev.chris.xt200companion

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import dev.chris.xt200companion.ui.XtApp
import dev.chris.xt200companion.ui.theme.XtTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        installSplashScreen()
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        val cameras = (application as XtApplication).cameras
        setContent {
            XtTheme {
                XtApp(cameras)
            }
        }
    }
}
