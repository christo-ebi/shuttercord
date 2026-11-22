package dev.chris.xt200companion

import android.app.Application
import dev.chris.xt200companion.data.AppSettings
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.link.CameraLinkService
import kotlinx.coroutines.MainScope

/** Owns the camera link for the whole process, so screens come and go without dropping it. */
class XtApplication : Application() {
    val settings: AppSettings by lazy { AppSettings(this) }
    val cameras: CameraRepository by lazy { CameraRepository(this, settings) }

    override fun onCreate() {
        super.onCreate()
        CameraLinkService.follow(this, MainScope(), cameras.link)
    }
}
