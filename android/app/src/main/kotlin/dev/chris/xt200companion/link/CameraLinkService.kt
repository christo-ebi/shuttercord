package dev.chris.xt200companion.link

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.util.Log
import androidx.core.app.NotificationCompat
import dev.chris.xt200companion.MainActivity
import dev.chris.xt200companion.R
import dev.chris.xt200companion.XtApplication
import dev.chris.xt200companion.data.LinkStatus
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

/**
 * Keeps the process alive while the app holds a link to the camera (connected,
 * importing, remote shooting), so turning the screen off or switching apps doesn't
 * drop a transfer. It owns nothing: the [dev.chris.xt200companion.data.CameraRepository]
 * does the work; this shows the ongoing notification and stops itself when the
 * link ends.
 */
class CameraLinkService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var watching = false

    private val cameras get() = (application as XtApplication).cameras

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_DISCONNECT -> cameras.disconnect()
            ACTION_STOP_IMPORT -> cameras.stopImport()
            ACTION_STOP_SHARING -> cameras.setShareLocation(false)
            ACTION_STOP_TIMER -> cameras.timer.stop()
            ACTION_STOP_SHUTTER -> cameras.releaseTileShutter()
        }
        val status = cameras.link.value
        // Must be called promptly after startForegroundService, even if we stop right away.
        goForeground(status ?: LinkStatus("Disconnecting", ""))
        if (!watching) {
            watching = true
            scope.launch {
                cameras.link.collect { s ->
                    if (s == null) {
                        stopForeground(STOP_FOREGROUND_REMOVE)
                        stopSelf()
                    } else if (types(s) != foregroundTypes) {
                        goForeground(s)
                    } else {
                        getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, notification(s))
                    }
                }
            }
        }
        return START_NOT_STICKY
    }

    /** The foreground types [foregroundTypes] was last started with. */
    private var foregroundTypes = -1

    /** Location sharing adds the location type, so fixes keep coming with the screen off. */
    private fun types(s: LinkStatus): Int {
        var t = ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
        if (s.withLocation && hasLocationPermission()) t = t or ServiceInfo.FOREGROUND_SERVICE_TYPE_LOCATION
        return t
    }

    private fun goForeground(s: LinkStatus) {
        val wanted = types(s)
        try {
            startForeground(NOTIFICATION_ID, notification(s), wanted)
            foregroundTypes = wanted
        } catch (e: SecurityException) {
            // The location type can only be added while the app is visible: carry on
            // without it (sharing then pauses its fixes while the app is in the background).
            Log.w(TAG, "foreground without location", e)
            startForeground(NOTIFICATION_ID, notification(s), ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
            // Try again with the next status change.
            foregroundTypes = ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
        }
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private fun notification(s: LinkStatus): Notification {
        val open = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val action = if (s.importing) {
            NotificationCompat.Action(0, "Stop import", self(ACTION_STOP_IMPORT, 1))
        } else if (s.timer) {
            NotificationCompat.Action(0, "Stop timer", self(ACTION_STOP_TIMER, 5))
        } else if (s.shutterOnly) {
            NotificationCompat.Action(0, "Stop", self(ACTION_STOP_SHUTTER, 4))
        } else if (s.sharingOnly) {
            NotificationCompat.Action(0, "Stop sharing", self(ACTION_STOP_SHARING, 3))
        } else {
            NotificationCompat.Action(0, "Disconnect", self(ACTION_DISCONNECT, 2))
        }
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(s.title)
            .setContentText(s.text)
            .setContentIntent(open)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setCategory(if (s.importing) NotificationCompat.CATEGORY_PROGRESS else NotificationCompat.CATEGORY_SERVICE)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .apply { s.progress?.let { setProgress(1000, (it * 1000).toInt(), false) } }
            .addAction(action)
            .build()
    }

    private fun self(action: String, code: Int): PendingIntent = PendingIntent.getService(
        this,
        code,
        Intent(this, CameraLinkService::class.java).setAction(action),
        PendingIntent.FLAG_IMMUTABLE,
    )

    companion object {
        private const val TAG = "CameraLinkService"
        private const val CHANNEL = "link"
        private const val NOTIFICATION_ID = 1
        private const val ACTION_DISCONNECT = "disconnect"
        private const val ACTION_STOP_IMPORT = "stop-import"
        private const val ACTION_STOP_SHARING = "stop-sharing"
        private const val ACTION_STOP_TIMER = "stop-timer"
        private const val ACTION_STOP_SHUTTER = "stop-shutter"

        /**
         * Start the service whenever the app holds a link. Call once, from the
         * Application. Links start from the app's own UI or its Quick Settings tile,
         * both of which may start a foreground service.
         */
        fun follow(context: Context, scope: CoroutineScope, link: kotlinx.coroutines.flow.StateFlow<LinkStatus?>) {
            val nm = context.getSystemService(NotificationManager::class.java)
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL, "Camera connection", NotificationManager.IMPORTANCE_LOW).apply {
                    description = "Shown while the app is connected to the camera, importing photos or sharing your location with it."
                    setShowBadge(false)
                },
            )
            scope.launch {
                link.map { it != null }.distinctUntilChanged().collect { active ->
                    if (!active) return@collect
                    try {
                        context.startForegroundService(Intent(context, CameraLinkService::class.java))
                    } catch (e: IllegalStateException) {
                        // Started while in the background (shouldn't happen): the link still
                        // works while the app is visible.
                        Log.w(TAG, "could not start the link service", e)
                    }
                }
            }
        }
    }
}
