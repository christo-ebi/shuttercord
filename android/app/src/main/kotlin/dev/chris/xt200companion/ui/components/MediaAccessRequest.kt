package dev.chris.xt200companion.ui.components

import android.app.Activity
import android.content.Intent
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.core.net.toUri
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.MediaAccess

/**
 * Asks for access to the phone's photos and videos ([MediaAccess]). Once it's
 * allowed, or Android stops asking (denied twice), the app's page in Android's
 * settings opens instead, where it can be changed.
 */
@Composable
fun rememberMediaAccessRequest(cameras: CameraRepository): () -> Unit {
    val context = LocalContext.current
    val access by cameras.mediaAccess.collectAsStateWithLifecycle()
    var settingsOnly by rememberSaveable { mutableStateOf(false) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        cameras.refreshPermissions()
        val activity = context as? Activity
        settingsOnly = MediaAccess.of(context) == MediaAccess.None &&
            activity?.shouldShowRequestPermissionRationale(MediaAccess.PERMISSIONS[0]) == false
    }
    return {
        if (access == MediaAccess.All || settingsOnly) {
            val page = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, "package:${context.packageName}".toUri())
            context.startActivity(page)
        } else {
            ask.launch(MediaAccess.PERMISSIONS)
        }
    }
}
