package dev.chris.xt200companion

import android.app.Application
import dev.chris.xt200companion.data.CameraRepository

/** Owns the camera link for the whole process, so screens come and go without dropping it. */
class XtApplication : Application() {
    val cameras: CameraRepository by lazy { CameraRepository(this) }
}
